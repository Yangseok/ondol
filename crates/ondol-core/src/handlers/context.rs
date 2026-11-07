//! 페이지 공통 컨텍스트 (D-159 분해) — 모든 HTML 렌더의 입력.
//!
//! `page_context` 는 코어에서 110곳이 부르는 **가장 뜨거운 공통 경로**다:
//! 사용자·메뉴 트리·사이트 설정·테마·CSRF·알림 수·언어·시간대를 한 번에 싣는다.
//! 메뉴 트리(D-050)·UI 언어(D-093)·설정 조회처럼 그 입력을 만드는 것들이 함께 산다.

use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder};
use serde::Serialize;
use tera::Context;
use tower_sessions::Session;

use crate::auth::CurrentUser;
use crate::domain::access::Capability;
use crate::entities::{menus, messages, notifications, site_settings};
use crate::error::Result;
use crate::security::CSRF_KEY;
use crate::AppState;

/// 사이트 환경설정 (site_settings 테이블, 기본값 보장)
#[derive(Serialize)]
pub struct SiteInfo {
    pub name: String,
    pub description: String,
    pub footer: String,
    pub theme: String,
    /// 검색엔진 사이트 인증 메타 (D-041) — 비면 렌더 안 함
    pub google_verification: String,
    pub naver_verification: String,
    /// 상단 공지 바 (D-063) — 비면 렌더 안 함
    pub announce: String,
    pub announce_link: String,
}

/// 모든 페이지 공통 컨텍스트: 현재 사용자, 메뉴, 테마, 알림 수, CSRF 토큰
/// 정적 자산 캐시 버스팅 버전 (D-051) — 프로세스 시작 시각. 재시작하면 값이 바뀌어
/// CSS/JS URL의 `?v=`가 갱신되고 브라우저가 새로 받는다.
pub fn asset_version() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs().to_string())
            .unwrap_or_else(|_| "1".to_string())
    })
}

/// 헤더 트리 메뉴 노드 (D-050) — 최상위 + 1뎁스 서브메뉴
#[derive(Serialize)]
pub struct MenuNode {
    pub id: i64,
    pub title: String,
    pub url: String,
    pub children: Vec<MenuNode>,
    /// 지금 이 메뉴 안에 있는가 (D-236) — 헤더가 `.menu-item.on` 을 붙이는 기준.
    pub active: bool,
}

fn node(m: &menus::Model) -> MenuNode {
    MenuNode {
        id: m.id,
        title: m.title.clone(),
        url: m.url.clone(),
        children: Vec::new(),
        active: false,
    }
}

/// 메뉴 URL 이 현재 경로를 품는가 (D-236).
///
/// 접두 비교를 문자열 그대로 하면 `/board/free` 가 `/board/freetalk` 까지 잡는다.
/// 그래서 경계는 반드시 `/` 여야 한다. 쿼리(`?page=2`)와 끝 슬래시는 비교 전에 떼어 낸다.
/// 루트(`/`)는 접두가 전부와 일치하므로 완전 일치일 때만 참이다.
pub fn menu_matches(path: &str, url: &str) -> bool {
    let cut = |s: &str| {
        let s = s.split(['?', '#']).next().unwrap_or(s);
        s.trim_end_matches('/').to_string()
    };
    let (path, url) = (cut(path), cut(url));
    if url.is_empty() {
        return path.is_empty();
    }
    path == url || path.strip_prefix(&url).is_some_and(|rest| rest.starts_with('/'))
}

/// 메뉴 트리의 제목을 표시 언어로 갈아 끼운다 (D-244).
///
/// 번역이 없는 항목은 원본을 그대로 둔다 — 운영자가 지은 이름을 코어가 지어낼 수는 없다.
pub fn localize_menu_tree(
    nodes: &mut [MenuNode],
    titles: &std::collections::HashMap<i64, String>,
) {
    for top in nodes.iter_mut() {
        if let Some(t) = titles.get(&top.id) {
            top.title = t.clone();
        }
        for child in top.children.iter_mut() {
            if let Some(t) = titles.get(&child.id) {
                child.title = t.clone();
            }
        }
    }
}

/// 현재 경로에 해당하는 메뉴에 `active` 를 세운다 (D-236).
///
/// 1뎁스는 링크가 아니라 묶음이므로 **자식 중 하나라도 맞으면 부모도 켠다** —
/// `/board/qna` 에 있을 때 "커뮤니티"가 꺼져 있으면 지금 어디 있는지 알 수 없다.
pub fn mark_active_menu(nodes: &mut [MenuNode], path: &str) {
    for top in nodes.iter_mut() {
        for child in top.children.iter_mut() {
            child.active = menu_matches(path, &child.url);
        }
        top.active = menu_matches(path, &top.url) || top.children.iter().any(|c| c.active);
    }
}

/// 평면 메뉴 목록(정렬 완료) → 2뎁스 트리. 부모 없는 항목은 최상위, parent_id가 가리키면 자식.
pub fn build_menu_tree(items: &[menus::Model]) -> Vec<MenuNode> {
    let mut tops: Vec<MenuNode> = items.iter().filter(|m| m.parent_id.is_none()).map(node).collect();
    for top in tops.iter_mut() {
        top.children = items
            .iter()
            .filter(|m| m.parent_id == Some(top.id))
            .map(node)
            .collect();
    }
    tops
}

/// 세션에 저장하는 UI 언어 키 (D-093). 전환은 `GET /lang/{code}`(handlers/user/).
pub const UI_LANG_KEY: &str = "ui_lang";

/// 현재 요청의 UI 언어 (D-093) — 세션 선택 > 사이트 기본(DEFAULT_LANG). 카탈로그가 있는
/// 언어만 유효. 핸들러가 얼럿 문구를 만들 때 `i18n::translate(&ui_lang(..), key)`로 쓴다.
pub async fn ui_lang(state: &AppState, session: &Session) -> String {
    session
        .get::<String>(UI_LANG_KEY)
        .await
        .ok()
        .flatten()
        .filter(|l| crate::i18n::available().contains(l))
        .unwrap_or_else(|| state.config.default_lang.clone())
}

pub async fn page_context(
    state: &AppState,
    session: &Session,
    user: &Option<CurrentUser>,
) -> Result<Context> {
    let mut ctx = Context::new();
    ctx.insert("user", user);

    // CSRF 토큰 발급 (D-016): 세션에 없으면 생성. 모든 POST 폼이 이 값을 함께 보낸다
    let csrf = match session.get::<String>(CSRF_KEY).await? {
        Some(t) => t,
        None => {
            let t = uuid::Uuid::new_v4().to_string();
            session.insert(CSRF_KEY, &t).await?;
            t
        }
    };
    ctx.insert("csrf_token", &csrf);
    // 업로드 총 용량 상한 — 전역 업로드 가드(base.html)가 어떤 폼이든 제출 전 검사에 쓴다 (D-098)
    ctx.insert("max_upload_mb", &state.config.max_upload_mb);

    let menu_list = menus::Entity::find()
        .order_by_asc(menus::Column::SortOrder)
        .order_by_asc(menus::Column::Id)
        .all(&state.db)
        .await?;
    // 표시 언어의 메뉴 제목 (D-244) — 번역이 없으면 원본(기본 언어)이 그대로 남는다
    let lang = ui_lang(state, session).await;
    let mut menu_tree = build_menu_tree(&menu_list);
    localize_menu_tree(&mut menu_tree, &super::localize::menu_titles(&state.pool, &lang).await?);
    mark_active_menu(&mut menu_tree, &super::current_request_path());
    ctx.insert("menus", &menu_tree);

    // 사이트 설정 일괄 로드 (이름/설명/푸터/테마)
    let settings: std::collections::HashMap<String, String> = site_settings::Entity::find()
        .all(&state.db)
        .await?
        .into_iter()
        .map(|s| (s.key, s.value))
        .collect();
    let get = |k: &str, d: &str| settings.get(k).cloned().unwrap_or_else(|| d.to_string());
    let mut site = SiteInfo {
        name: get("site_name", "Ondol"),
        description: get("site_description", ""),
        footer: get("footer_text", ""),
        theme: get("theme", "default"),
        google_verification: get("google_site_verification", ""),
        naver_verification: get("naver_site_verification", ""),
        announce: get("announce_text", ""),
        announce_link: get("announce_link", ""),
    };
    // 테마 CSS 경로 (D-066): 모든 테마가 패키지(themes/<id>/assets/style.css). 활성 테마 패키지가
    // 설치돼 있지 않으면(파생 사이트가 DB만 복제했거나 패키지를 외부에서 제거한 경우 등) default로
    // 정규화해 유령 테마가 노출되지 않게 한다.
    //
    // 존재 확인은 **요청마다 stat 하지 않는다** (D-263) — `theme_assets` 가 테마당 한 번만
    // 보고 프로세스 메모에 담으며, 패키지 설치·삭제·전환 시 `invalidate_package_caches`가
    // 비운다. `page_context` 는 코어에서 110곳이 부르는 가장 뜨거운 경로다.
    let themes_dir = &state.config.themes_dir;
    let assets = |id: &str| crate::handlers::render::theme_assets(themes_dir, id);
    if site.theme != "default" && !assets(&site.theme).installed {
        site.theme = "default".to_string();
    }
    ctx.insert("theme", &site.theme);
    let theme_css = if assets(&site.theme).has_css {
        format!("/themes/{}/assets/style.css", site.theme)
    } else {
        "/themes/default/assets/style.css".to_string()
    };
    ctx.insert("theme_css", &theme_css);
    ctx.insert("site", &site);
    // 전역 site_url (D-041) — OG/canonical/JSON-LD에서 절대 URL 구성에 사용
    ctx.insert("site_url", &state.config.site_url);
    ctx.insert("asset_version", asset_version()); // CSS 캐시 버스팅 (D-051)
    // 현재 UI 언어 (D-075/D-093) — 템플릿에서 {{ t(key=..., lang=lang) }} 로 번역 조회.
    // 세션 선택(GET /lang/{code}) > 사이트 기본 언어. langs는 헤더 전환기 렌더용.
    ctx.insert("lang", &lang);
    // 표시 시간대 (D-146) — 템플릿의 `date(timezone=tz)` 가 쓴다. 예전에는 55곳에
    // "Asia/Seoul" 이 리터럴로 박혀 있어 다른 시간대의 파생 사이트가 손댈 수 없었다.
    ctx.insert("tz", &state.config.site_timezone);
    ctx.insert("langs", &crate::i18n::available());

    let (unread, unread_msg) = match user {
        Some(u) => (
            notifications::Entity::find()
                .filter(notifications::Column::UserId.eq(u.id))
                .filter(notifications::Column::IsRead.eq(false))
                .count(&state.db)
                .await? as i64,
            messages::Entity::find()
                .filter(messages::Column::ReceiverId.eq(u.id))
                .filter(messages::Column::IsRead.eq(false))
                .count(&state.db)
                .await? as i64,
        ),
        None => (0, 0),
    };
    ctx.insert("unread_count", &unread);
    ctx.insert("unread_msg_count", &unread_msg);
    // AI 보조 활성 여부 — 관리자 + admin_assist 배정이 있을 때만 노출 (D-064/D-071, 관리자 전용).
    // 폼 위젯·/compose 링크 표시의 단일 기준. 백엔드 핸들러도 동일하게 관리자 게이팅한다.
    // 판정 기준은 네비(admin/_nav.html 의 `su`)·컴포저 핸들러와 **같은 것**을 쓴다 (D-048).
    // 예전에는 여기와 핸들러가 `is_admin`, 네비가 `is_admin or superadmin 캡` 으로 갈려 있어
    // 한쪽만 손대면 "보이는데 눌러도 안 되는 메뉴"가 생기는 구조였다.
    let is_admin = user.as_ref().map(|u| u.has(Capability::SuperAdmin)).unwrap_or(false);
    let ai_enabled = is_admin
        && crate::ai::resolve_preset(&state.pool, &state.config.app_secret, "admin_assist")
            .await
            .ok()
            .flatten()
            .is_some();
    ctx.insert("ai_enabled", &ai_enabled);

    // 관리자 전용 게시판 메뉴 (D-246) — 관리 헤더의 "내부 게시판" 드롭다운.
    // 내부 게시판은 URL이 /board/{slug} 그대로라 링크 없이는 진입할 방법이 없다.
    // 스태프(관리 권한 보유자)에게만 조회한다 — 일반 회원 요청에는 쿼리 자체가 나가지 않는다.
    let staff_boards: Vec<StaffBoardLink> = match user {
        Some(u) if u.access().is_staff() => {
            let rows: Vec<(String, String, String)> = sqlx::query_as(
                &format!(
                    "SELECT b.slug, {bname} AS name, b.staff_cap FROM boards b{bjoin}
                      WHERE b.audience = 'staff' ORDER BY b.id",
                    bname = super::localize::BOARD_NAME,
                    bjoin = super::localize::board_join(1),
                ),
            )
            .bind(&lang)
            .fetch_all(&state.pool)
            .await?;
            let access = u.access();
            rows.into_iter()
                // 들어갈 수 없는 게시판은 메뉴에도 없다 — "보이는 메뉴 = 쓸 수 있는 메뉴" (D-048)
                .filter(|(_, _, cap)| {
                    crate::domain::board_audience::can_enter(
                        crate::domain::board_audience::STAFF,
                        cap,
                        Some(&access),
                    )
                })
                .map(|(slug, name, _)| StaffBoardLink { slug, name })
                .collect()
        }
        _ => Vec::new(),
    };
    ctx.insert("staff_boards", &staff_boards);

    // 글 운영 화면 노출 (D-287) — 담당자(D-049)는 관리 권한이 없어 `user.caps` 로는 못 가린다.
    // 가드(`BoardDesk`)와 같은 판정을 써서 "보이는 메뉴 = 쓸 수 있는 메뉴"(D-048)를 지킨다.
    let can_manage_posts = match user {
        Some(u) => crate::auth::can_open_board_desk(&state.pool, u).await?,
        None => false,
    };
    ctx.insert("can_manage_posts", &can_manage_posts);

    Ok(ctx)
}

/// 관리 헤더의 내부 게시판 링크 (D-246)
#[derive(serde::Serialize)]
struct StaffBoardLink {
    slug: String,
    name: String,
}

// ----- Phase 4 공통 헬퍼 (D-021) -----

/// site_settings 단일 키 조회 (없으면 기본값)
pub async fn setting_value(state: &AppState, key: &str, default: &str) -> Result<String> {
    Ok(site_settings::Entity::find_by_id(key.to_string())
        .one(&state.db)
        .await?
        .map(|s| s.value)
        .unwrap_or_else(|| default.to_string()))
}

/// 금지어 검사: 걸린 단어를 돌려준다 (대소문자 무시)
// 금칙어 매처는 콘텐츠 분류의 도메인 규칙 → domain/classify.rs로 이전(D-136 Phase 1, 단일 경로 D-084).
// 기존 호출부(super::find_banned_word)를 위해 재수출한다.
pub use crate::domain::classify::find_banned_word;

/// 도배 방지: 마지막 글/댓글 작성 후 설정 간격이 지났는지 (true = 작성 가능)
pub async fn check_write_interval(state: &AppState, session: &Session) -> Result<bool> {
    let interval: i64 = setting_value(state, "write_interval_sec", "30")
        .await?
        .parse()
        .unwrap_or(30);
    if interval <= 0 {
        return Ok(true);
    }
    let last: Option<i64> = session.get("last_write_at").await?;
    let now = chrono::Utc::now().timestamp();
    Ok(last.map(|l| now - l >= interval).unwrap_or(true))
}

pub async fn mark_write(session: &Session) -> Result<()> {
    session
        .insert("last_write_at", chrono::Utc::now().timestamp())
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{mark_active_menu, menu_matches, MenuNode};

    fn n(url: &str, children: Vec<MenuNode>) -> MenuNode {
        MenuNode {
            id: 0,
            title: url.to_string(),
            url: url.to_string(),
            children,
            active: false,
        }
    }

    #[test]
    fn menu_match_needs_a_slash_boundary() {
        assert!(menu_matches("/board/free", "/board/free"));
        // 쿼리·끝 슬래시는 판정에 끼어들지 않는다
        assert!(menu_matches("/board/free?page=2", "/board/free"));
        assert!(menu_matches("/board/free/", "/board/free"));
        // 하위 경로는 같은 메뉴 안이다
        assert!(menu_matches("/shop/orders", "/shop"));
        // **접두가 걸치기만 한 것은 아니다** — 이것 때문에 경계 검사가 있다
        assert!(!menu_matches("/board/freetalk", "/board/free"));
        assert!(!menu_matches("/shopping", "/shop"));
        // 루트는 완전 일치일 때만 — 아니면 모든 경로가 "홈"이 된다
        assert!(menu_matches("/", "/"));
        assert!(!menu_matches("/board/free", "/"));
    }

    #[test]
    fn parent_lights_up_when_a_child_matches() {
        let mut menus = vec![
            n("/board/free", vec![n("/board/free", vec![]), n("/board/qna", vec![])]),
            n("/board/notice", vec![]),
        ];
        mark_active_menu(&mut menus, "/board/qna");
        assert!(menus[0].active, "자식(질문답변)이 맞으면 묶음(커뮤니티)도 켜져야 한다");
        assert!(!menus[0].children[0].active);
        assert!(menus[0].children[1].active);
        assert!(!menus[1].active);

        // 아무 데도 속하지 않는 경로(홈 등)에서는 전부 꺼진다
        let mut menus = vec![n("/board/free", vec![n("/board/free", vec![])])];
        mark_active_menu(&mut menus, "/");
        assert!(!menus[0].active);
    }
}
