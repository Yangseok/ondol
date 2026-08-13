//! 공개 API 루트 (D-057/D-112) — 사이트 메타 + 도메인별 엔드포인트.
//!
//! 1,279줄 한 파일이었다. `openapi` 하나가 263줄이고 게시판·상점·예약·책이 뒤섞여,
//! "이 엔드포인트가 어떤 스코프를 요구하는가"를 읽으려면 파일 전체를 훑어야 했다.
//! 도메인별로 갈랐다 (D-160) — 여기 남은 것은 **모두가 쓰는 것**(페이징·공개 레벨)뿐이다.
//!
//! 재수출로 `api::public::*` 기존 경로는 그대로 동작한다.

#[cfg(feature = "studio")]
pub mod books;
#[cfg(feature = "chat")]
pub mod chat;
pub mod content;
/// 친구 (§11-2) — 대화와 다른 애그리게이트라 파일도 따로 (D-160)
#[cfg(feature = "chat")]
pub mod friends;
/// 초대 링크·공개 채널 (§11-5) — 대화 밖의 사람을 다루므로 파일도 따로 (D-160)
#[cfg(feature = "chat")]
pub mod invites;
/// 신고·차단 (§11-3) — 짝으로 가는 기능이라 한 파일에
#[cfg(feature = "chat")]
pub mod moderation;
pub mod openapi;
#[cfg(feature = "reserve")]
pub mod reserve;
#[cfg(feature = "shop")]
pub mod shop;
pub mod writes;

#[cfg(feature = "studio")]
pub use books::*;
#[cfg(feature = "chat")]
pub use chat::*;
pub use content::*;
#[cfg(feature = "chat")]
pub use friends::*;
#[cfg(feature = "chat")]
pub use invites::*;
#[cfg(feature = "chat")]
pub use moderation::*;
pub use openapi::*;
#[cfg(feature = "reserve")]
pub use reserve::*;
#[cfg(feature = "shop")]
pub use shop::*;
pub use writes::*;

use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use sea_orm::{EntityTrait, QueryOrder};
use serde::Deserialize;
use serde_json::json;

use crate::AppState;
use super::*;

/// 인프라 오류(DB 등) → 500. 원인은 로그로만 남기고 클라이언트에는 일반화된 메시지를 준다
/// (`db_500` 과 같은 정책이지만 서비스 계층의 [`crate::error::AppError`] 를 받는다).
///
/// 채팅과 친구가 **함께 쓴다** — 두 파일에 각자 두면 한쪽만 로그 형식을 고치는 일이 생긴다.
#[cfg(feature = "chat")]
pub(super) fn infra_500(e: crate::error::AppError) -> axum::response::Response {
    tracing::error!("[api/chat] {e:?}");
    err_json(
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        "server_error",
        "Internal server error.",
    )
}

/// 채팅·친구의 행위 주체 — **사용자 토큰만** 허용한다.
///
/// `actor_user_id`(클라이언트의 서비스 회원으로 대체)를 쓰지 않는 이유: 그러면 앱 토큰
/// 하나로 서비스 계정이 남의 대화에 글을 쓰고 남에게 친구 요청을 보낸다. "누가 했는가"는
/// 위임된 사용자 본인이어야 한다.
// Err에 완성된 JSON 응답을 담는 것이 이 계층의 관례다 (`require_scope` 와 동일).
#[cfg(feature = "chat")]
#[allow(clippy::result_large_err)]
pub(super) fn actor(auth: &ApiAuth) -> std::result::Result<i64, axum::response::Response> {
    auth.user_id.ok_or_else(|| {
        err_json(
            axum::http::StatusCode::FORBIDDEN,
            "user_token_required",
            "Chat requires a user-delegated token (authorization_code).",
        )
    })
}

/// 활성 테마 `theme.toml`의 `[tokens]` 섹션을 파싱한다(디자인 토큰 → 헤드리스 프론트에 전달).
/// 공개 API 요청 경로라 비동기 fs 사용 (블로킹 I/O 회피, D-090 후속).
async fn theme_tokens(state: &AppState, theme: &str) -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    let path = std::path::Path::new(&state.config.themes_dir)
        .join(theme)
        .join("theme.toml");
    let Ok(text) = tokio::fs::read_to_string(path).await else {
        return out;
    };
    let mut in_tokens = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_tokens = line == "[tokens]";
            continue;
        }
        if in_tokens {
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim().trim_matches('"');
                let v = v.trim().trim_matches('"');
                if !k.is_empty() {
                    out.insert(k.to_string(), serde_json::Value::String(v.to_string()));
                }
            }
        }
    }
    out
}

/// GET /api/site (공개, 토큰 불필요) — 헤드리스 프론트(Next/Vue)가 사이트 크롬을 그리는 데 필요한
/// 사이트 메타 + 네비게이션(메뉴 트리) + 디자인 토큰 + 렌더 모드를 한 번에 제공한다 (D-066 P3).
pub async fn site(
    State(state): State<AppState>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> ApiResult {
    // 메뉴 제목이 언어를 따라가게 됐으므로(D-244) 헤드리스도 언어를 고를 수 있어야 한다.
    // `?lang=` 이 없거나 카탈로그에 없는 값이면 사이트 기본 언어 — 세션이 없는 API 라
    // Accept-Language 자동 감지(D-096)는 하지 않는다. 고르는 것은 프런트의 몫이다.
    let lang = q
        .get("lang")
        .filter(|l| crate::i18n::available().contains(l))
        .cloned()
        .unwrap_or_else(|| state.config.default_lang.clone());
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM site_settings")
        .fetch_all(&state.pool)
        .await
        .map_err(db_500)?;
    let map: std::collections::HashMap<String, String> = rows.into_iter().collect();
    let get = |k: &str, d: &str| map.get(k).cloned().unwrap_or_else(|| d.to_string());

    let menu_list = crate::entities::menus::Entity::find()
        .order_by_asc(crate::entities::menus::Column::SortOrder)
        .order_by_asc(crate::entities::menus::Column::Id)
        .all(&state.db)
        .await
        .map_err(db_500)?;
    let mut menus = crate::handlers::build_menu_tree(&menu_list);
    let titles = crate::handlers::localize::menu_titles(&state.pool, &lang)
        .await
        .map_err(|_| db_500(sqlx::Error::RowNotFound))?;
    crate::handlers::localize_menu_tree(&mut menus, &titles);
    // 활성 테마 패키지가 없으면 default로 정규화(유령 테마/빈 토큰 방지).
    let theme = {
        let t = get("theme", "default");
        let pkg_dir = std::path::Path::new(&state.config.themes_dir).join(&t);
        let is_dir = tokio::fs::metadata(&pkg_dir).await.map(|m| m.is_dir()).unwrap_or(false);
        if t != "default" && !is_dir {
            "default".to_string()
        } else {
            t
        }
    };
    let tokens = theme_tokens(&state, &theme).await;

    Ok(Json(json!({
        "site": {
            "name": get("site_name", "Ondol"),
            "description": get("site_description", ""),
            "footer": get("footer_text", ""),
            "url": state.config.site_url,
        },
        "render_mode": get("render_mode", "classic"),
        "theme": theme,
        "tokens": tokens,
        "menus": menus,
    }))
    .into_response())
}

#[derive(Deserialize, Default)]
pub struct PageQuery {
    pub page: Option<i64>,
    pub per_page: Option<i64>,
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub category: Option<i64>,
    /// 게시글 카테고리 정확 일치 필터 (jobs/realestate 등 목록 칩, D-114)
    #[serde(default)]
    pub cat: String,
}

/// 앱 토큰은 비로그인 주체 → 공개(목록 레벨 1) 콘텐츠만.
const PUBLIC_LEVEL: i64 = 1;

/// 페이지 상한 (D-138) — `(page - 1) * per` 오버플로 방지.
/// `per_page`는 clamp 되어 있었는데 `page`는 무제한이라 `?page=i64::MAX`로 곱셈이 넘쳤다
/// (릴리스는 랩어라운드 → 음수 OFFSET 으로 DB 오류 500, 디버그는 패닉).
/// 실사용 상한을 넉넉히 두면서 곱셈이 절대 넘치지 않는 값.
const MAX_PAGE: i64 = 1_000_000;

fn paging(q: &PageQuery) -> (i64, i64, i64) {
    let page = q.page.unwrap_or(1).clamp(1, MAX_PAGE);
    let per = q.per_page.unwrap_or(20).clamp(1, 100);
    (page, per, (page - 1) * per)
}

#[cfg(test)]
mod paging_tests {
    use super::*;

    fn q(page: Option<i64>, per: Option<i64>) -> PageQuery {
        PageQuery { page, per_page: per, ..Default::default() }
    }

    #[test]
    fn defaults_to_first_page() {
        assert_eq!(paging(&q(None, None)), (1, 20, 0));
    }

    #[test]
    fn per_page_is_clamped() {
        assert_eq!(paging(&q(Some(1), Some(9999))).1, 100);
        assert_eq!(paging(&q(Some(1), Some(0))).1, 1);
    }

    #[test]
    fn page_is_clamped_and_offset_never_overflows() {
        // 예전에는 (page-1)*per 이 i64 를 넘겨 음수 OFFSET 이 됐다
        let (page, _, offset) = paging(&q(Some(i64::MAX), Some(100)));
        assert_eq!(page, MAX_PAGE);
        assert!(offset > 0, "오프셋이 음수가 되면 안 된다: {offset}");
        let (_, _, neg) = paging(&q(Some(-5), Some(20)));
        assert_eq!(neg, 0, "음수 페이지는 첫 페이지로");
    }
}
