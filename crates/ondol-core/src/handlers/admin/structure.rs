use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::domain::access::Capability;
use crate::entities::{
    board_groups, boards, menus,
    users,
};
use crate::error::Result;
use crate::AppState;
use crate::handlers::{page_context, render};
use super::{IdsForm, installed_skins};
use crate::handlers::guard::{caps, RequireCap};

#[derive(Serialize, sqlx::FromRow)]
struct BoardRow {
    id: i64,
    slug: String,
    name: String,
    description: String,
    write_level: i64,
    group_name: Option<String>,
    manager_name: Option<String>,
    manager_count: i64,
    skin: String,
    skin_opts: String,
    audience: String,
    staff_cap: String,
    post_count: i64,
}

#[derive(Deserialize)]
pub struct BoardForm {
    /// 수정 폼은 slug를 보내지 않으므로(고정값) 기본값을 허용한다
    #[serde(default)]
    pub slug: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub group_id: String,
    #[serde(default)]
    pub categories: String,
    #[serde(default)]
    pub skin: String,
    /// 스킨 옵션 (D-097) — 스킨이 해석하는 불투명 문자열(예: photo의 "dark").
    #[serde(default)]
    pub skin_opts: String,
    // 권한 레벨/포인트 (D-019) — 생성 폼은 보내지 않으므로 기본값 사용
    pub list_level: Option<i64>,
    pub read_level: Option<i64>,
    pub write_level: Option<i64>,
    pub comment_level: Option<i64>,
    pub download_level: Option<i64>,
    /// 기본 언어 외 이름/설명/카테고리 — `n_en` `d_en` `c_en` 처럼 받는다 (D-244)
    #[serde(flatten)]
    pub tr: std::collections::HashMap<String, String>,
    pub point_write: Option<i64>,
    pub point_comment: Option<i64>,
    pub point_download: Option<i64>,
    /// 부관리자 아이디(username). 빈 값이면 해제
    #[serde(default)]
    pub manager: String,
    /// 공개 대상 (D-246): "site"=사이트 공개, "staff"=관리자 전용(내부).
    /// **필드가 없으면 `None`** — 부분 폼 제출에 공개/비공개가 뒤집히지 않도록 기존 값을 유지한다.
    #[serde(default)]
    pub audience: Option<String>,
    /// 관리자 전용일 때 요구할 관리 권한 키 (D-246). 빈 값이면 스태프 전원.
    /// audience 와 같은 이유로 `Option`.
    #[serde(default)]
    pub staff_cap: Option<String>,
}

#[derive(Deserialize)]
pub struct GroupForm {
    pub name: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
    /// 기본 언어 외 이름 — `t_en` `t_ja` (D-244)
    #[serde(flatten)]
    pub tr: std::collections::HashMap<String, String>,
}

#[derive(Deserialize)]
pub struct MenuForm {
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
    /// 상위 메뉴 id 문자열 (빈 값=최상위, D-050)
    #[serde(default)]
    pub parent: String,
    /// 기본 언어 외 제목 — `t_en` `t_ja` 처럼 언어 코드를 붙여 받는다 (D-244).
    /// 비워 두면 그 언어의 번역 행을 지운다(= 번역 안 함, 원본으로 폴백).
    #[serde(flatten)]
    pub tr: std::collections::HashMap<String, String>,
}

/// 게시판 폼의 `n_/d_/c_<lang>` 을 언어별로 모아 저장한다 (D-244).
async fn save_board_translations(
    state: &AppState,
    board_id: i64,
    tr: &std::collections::HashMap<String, String>,
) -> Result<()> {
    for lang in crate::i18n::available() {
        if lang == state.config.default_lang {
            continue; // 기본 언어는 원본 컬럼이 담당한다
        }
        let get = |p: &str| tr.get(&format!("{p}_{lang}")).cloned().unwrap_or_default();
        let text = crate::handlers::localize::BoardText {
            name: get("n"),
            description: get("d"),
            categories: get("c"),
        };
        crate::handlers::localize::save_board_text(&state.pool, board_id, &lang, &text).await?;
    }
    Ok(())
}

/// `t_<lang>` 필드에서 (언어, 값) 을 뽑는다. 카탈로그에 없는 언어는 버린다 (D-244).
fn form_translations(
    tr: &std::collections::HashMap<String, String>,
) -> Vec<(String, String)> {
    let avail = crate::i18n::available();
    tr.iter()
        .filter_map(|(k, v)| k.strip_prefix("t_").map(|l| (l.to_string(), v.clone())))
        .filter(|(l, _)| avail.contains(l))
        .collect()
}

/// GET /admin/boards — 게시판 목록(이름/주소 검색 + 페이지네이션). 등록은 /new로 분리.
pub async fn boards(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Boards>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM boards b WHERE ($1 = '' OR b.name ILIKE $2 OR b.slug ILIKE $2)",
    )
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let board_list = sqlx::query_as::<_, BoardRow>(
        r#"SELECT b.id, b.slug, b.name, b.description, b.write_level, b.skin, b.skin_opts,
                  b.audience, b.staff_cap,
                  g.name AS group_name, m.username AS manager_name,
                  (SELECT COUNT(*) FROM board_managers bm WHERE bm.board_id = b.id) AS manager_count,
                  (SELECT COUNT(*) FROM posts p WHERE p.board_id = b.id) AS post_count
           FROM boards b
           LEFT JOIN board_groups g ON g.id = b.group_id
           LEFT JOIN users m ON m.id = b.manager_id
           WHERE ($1 = '' OR b.name ILIKE $2 OR b.slug ILIKE $2)
           ORDER BY b.id LIMIT $3 OFFSET $4"#,
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("boards", &board_list);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/boards.html", &ctx)?.into_response())
}

/// 관리자 전용 게시판이 요구할 수 있는 권한 목록 (id, 표시명) — 표시명은 카탈로그 `cap.<id>` (D-093/D-246).
async fn staff_cap_options(state: &AppState, session: &Session) -> Vec<(String, String)> {
    let lang = crate::handlers::ui_lang(state, session).await;
    state
        .capabilities
        .iter()
        .map(|c| (c.as_str().to_string(), crate::i18n::translate(&lang, &c.i18n_key())))
        .collect()
}

/// GET /admin/boards/new — 새 게시판 등록 폼
pub async fn board_new_form(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Boards>) -> Result<Response> {
    let groups = board_groups::Entity::find()
        .order_by_asc(board_groups::Column::SortOrder)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("groups", &groups);
    ctx.insert("skins", &installed_skins(&state).await);
    ctx.insert("staff_caps", &staff_cap_options(&state, &session).await);
    Ok(render(&state, "admin/board_new.html", &ctx)?.into_response())
}

fn parse_group_id(raw: &str) -> Option<i64> {
    raw.parse::<i64>().ok()
}

async fn normalize_skin(state: &AppState, raw: &str) -> String {
    // 기본 목록(list, 코어) 또는 설치된 스킨 패키지(gallery/blog/magazine…) id만 통과 (D-066).
    // gallery/blog도 이제 skins/ 패키지라 installed_skins로 검증된다.
    if raw == "list" {
        return "list".to_string();
    }
    if installed_skins(state).await.iter().any(|(id, _)| id == raw) {
        raw.to_string()
    } else {
        "list".to_string()
    }
}

fn clamp_level(v: Option<i64>, fallback: i64) -> i64 {
    v.unwrap_or(fallback).clamp(1, 10)
}

/// 폼의 공개 대상 → 저장값 (D-246).
///
/// **아는 값이 왔을 때만 바꾸고, 아니면 현재 값을 유지한다.** 저장된 값을 해석하는
/// `Audience::parse` 는 "site 가 아니면 닫힘"이 옳지만(유출 방지), 폼 입력에 같은 규칙을 쓰면
/// audience 필드를 담지 않은 부분 폼 제출 하나로 **공개 게시판이 통째로 잠긴다**.
/// 뒤집힘은 양방향 모두 사고이므로, 명시적 지정이 없으면 아무 일도 일어나지 않는 편이 맞다.
fn resolve_audience(submitted: Option<&str>, current: &str) -> String {
    use crate::domain::board_audience::{Audience, SITE, STAFF};
    match submitted.map(str::trim) {
        Some(STAFF) => STAFF.to_string(),
        Some(SITE) => SITE.to_string(),
        // 값이 없거나 모르는 값 → 현재 값 유지(현재 값 해석은 닫힘 우선 규칙 그대로)
        _ => Audience::parse(current).as_str().to_string(),
    }
}

/// 관리자 전용 게시판이 요구할 권한 키 (D-246).
///
/// **실재하는 권한만 통과시킨다** — 오타가 저장되면 슈퍼관리자 외에는 아무도 못 여는
/// 게시판이 만들어지고, 원인이 화면 어디에도 드러나지 않는다.
/// 사이트 정의 권한(D-164)도 `state.capabilities` 에 들어 있으므로 함께 검증된다.
fn resolve_staff_cap(
    state: &AppState,
    audience: &str,
    submitted: Option<&str>,
    current: &str,
) -> String {
    if audience != crate::domain::board_audience::STAFF {
        return String::new(); // 공개 게시판에 요구 권한이 남아 있으면 혼란만 준다
    }
    let key = submitted.map(str::trim).unwrap_or(current);
    match crate::domain::access::parse(&state.capabilities, key) {
        Some(cap) => cap.as_str().to_string(),
        None => String::new(), // 스태프 전원
    }
}

/// 부관리자 username → 회원 id (없거나 빈 값이면 None)
async fn resolve_manager(state: &AppState, username: &str) -> Result<Option<i64>> {
    let name = username.trim();
    if name.is_empty() {
        return Ok(None);
    }
    Ok(users::Entity::find()
        .filter(users::Column::Username.eq(name))
        .one(&state.db)
        .await?
        .map(|u| u.id))
}

/// 공백/쉼표/줄바꿈으로 구분된 username 목록 → 실재 회원 id (D-049 다중 관리자)
async fn resolve_managers(state: &AppState, raw: &str) -> Result<Vec<i64>> {
    let names: Vec<String> = raw
        .split([',', ' ', '\n', '\r', '\t'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM users WHERE username = ANY($1)")
        .bind(&names)
        .fetch_all(&state.pool)
        .await?;
    Ok(ids)
}

/// 게시판 관리자 명단(board_managers) 교체 + 대표 manager_id 동기화
async fn set_board_managers(state: &AppState, board_id: i64, manager_ids: &[i64]) -> Result<()> {
    sqlx::query("DELETE FROM board_managers WHERE board_id = $1")
        .bind(board_id)
        .execute(&state.pool)
        .await?;
    for uid in manager_ids {
        sqlx::query("INSERT INTO board_managers (board_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(board_id)
            .bind(uid)
            .execute(&state.pool)
            .await?;
    }
    Ok(())
}

pub async fn board_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Form(form): Form<BoardForm>,
) -> Result<Redirect> {
    let slug = form.slug.trim().to_lowercase();
    let name = form.name.trim();
    let audience = resolve_audience(form.audience.as_deref(), crate::domain::board_audience::SITE);
    if !slug.is_empty()
        && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !name.is_empty()
    {
        let exists = boards::Entity::find()
            .filter(boards::Column::Slug.eq(&slug))
            .one(&state.db)
            .await?;
        if exists.is_none() {
            boards::ActiveModel {
                slug: Set(slug.clone()),
                name: Set(name.to_string()),
                description: Set(form.description.trim().to_string()),
                group_id: Set(parse_group_id(&form.group_id)),
                categories: Set(form.categories.trim().to_string()),
                skin: Set(normalize_skin(&state, &form.skin).await),
                skin_opts: Set(form.skin_opts.trim().to_string()),
                list_level: Set(clamp_level(form.list_level, 1)),
                read_level: Set(clamp_level(form.read_level, 1)),
                write_level: Set(clamp_level(form.write_level, 2)),
                comment_level: Set(clamp_level(form.comment_level, 2)),
                download_level: Set(clamp_level(form.download_level, 2)),
                point_write: Set(form.point_write.unwrap_or(10)),
                point_comment: Set(form.point_comment.unwrap_or(5)),
                point_download: Set(form.point_download.unwrap_or(0).max(0)),
                audience: Set(audience.clone()),
                staff_cap: Set(resolve_staff_cap(&state, &audience, form.staff_cap.as_deref(), "")),
                manager_id: Set(resolve_manager(&state, &form.manager).await?),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
            if let Some(id) = crate::handlers::localize::board_id_by_slug(&state.db, &slug).await? {
                save_board_translations(&state, id, &form.tr).await?;
            }
        }
    }
    Ok(Redirect::to("/admin/boards"))
}

pub async fn board_edit_form(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Boards>,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(board) = boards::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/boards").into_response());
    };
    let groups = board_groups::Entity::find()
        .order_by_asc(board_groups::Column::SortOrder)
        .all(&state.db)
        .await?;
    // 게시판 관리자 명단 (D-049): board_managers의 username 목록
    let managers: Vec<String> = sqlx::query_scalar(
        "SELECT u.username FROM board_managers bm JOIN users u ON u.id = bm.user_id WHERE bm.board_id = $1 ORDER BY u.username",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    // 권한 등급(member_groups)을 드롭다운으로 — 순위(rank)가 곧 저장값 (D-048 #2)
    #[derive(Serialize, sqlx::FromRow)]
    struct PermGroup {
        name: String,
        rank: i64,
    }
    let perm_groups: Vec<PermGroup> = sqlx::query_as(
        "SELECT DISTINCT ON (rank) name, rank FROM member_groups ORDER BY rank, sort_order",
    )
    .fetch_all(&state.pool)
    .await?;
    let perm_ranks: Vec<i64> = perm_groups.iter().map(|g| g.rank).collect();
    // 기본 언어를 뺀 나머지 언어의 값 (D-244) — 없으면 빈 칸으로 나온다
    let saved = crate::handlers::localize::all_board_texts(&state.pool, id).await?;
    #[derive(Serialize)]
    struct AltText {
        lang: String,
        name: String,
        description: String,
        categories: String,
    }
    let alt: Vec<AltText> = crate::i18n::available()
        .into_iter()
        .filter(|l| *l != state.config.default_lang)
        .map(|l| {
            let t = saved.get(&l);
            AltText {
                name: t.map(|t| t.name.clone()).unwrap_or_default(),
                description: t.map(|t| t.description.clone()).unwrap_or_default(),
                categories: t.map(|t| t.categories.clone()).unwrap_or_default(),
                lang: l,
            }
        })
        .collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("board", &board);
    ctx.insert("alt_texts", &alt);
    ctx.insert("groups", &groups);
    ctx.insert("managers", &managers.join(", "));
    ctx.insert("perm_groups", &perm_groups);
    ctx.insert("perm_ranks", &perm_ranks);
    ctx.insert("skins", &installed_skins(&state).await);
    ctx.insert("staff_caps", &staff_cap_options(&state, &session).await);
    Ok(render(&state, "admin/board_edit.html", &ctx)?.into_response())
}

pub async fn board_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Path(id): Path<i64>,
    Form(form): Form<BoardForm>,
) -> Result<Redirect> {
    let Some(board) = boards::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/boards"));
    };
    let name = form.name.trim();
    if !name.is_empty() {
        // 다중 관리자 (D-049): username 목록 → board_managers, 대표는 manager_id에 동기화(목록 표시용)
        let manager_ids = resolve_managers(&state, &form.manager).await?;
        // 공개 대상(D-246)은 폼이 값을 보냈을 때만 바뀐다 — 아래에서 board 가 소비되므로 먼저 복사한다
        let (prev_audience, prev_staff_cap) = (board.audience.clone(), board.staff_cap.clone());
        let mut am: boards::ActiveModel = board.into();
        am.name = Set(name.to_string());
        am.description = Set(form.description.trim().to_string());
        am.group_id = Set(parse_group_id(&form.group_id));
        am.categories = Set(form.categories.trim().to_string());
        am.skin = Set(normalize_skin(&state, &form.skin).await);
        am.skin_opts = Set(form.skin_opts.trim().to_string());
        am.list_level = Set(clamp_level(form.list_level, 1));
        am.read_level = Set(clamp_level(form.read_level, 1));
        am.write_level = Set(clamp_level(form.write_level, 2));
        am.comment_level = Set(clamp_level(form.comment_level, 2));
        am.download_level = Set(clamp_level(form.download_level, 2));
        am.point_write = Set(form.point_write.unwrap_or(10));
        am.point_comment = Set(form.point_comment.unwrap_or(5));
        am.point_download = Set(form.point_download.unwrap_or(0).max(0));
        let audience = resolve_audience(form.audience.as_deref(), &prev_audience);
        am.staff_cap =
            Set(resolve_staff_cap(&state, &audience, form.staff_cap.as_deref(), &prev_staff_cap));
        am.audience = Set(audience);
        am.manager_id = Set(manager_ids.first().copied());
        am.update(&state.db).await?;
        set_board_managers(&state, id, &manager_ids).await?;
        save_board_translations(&state, id, &form.tr).await?;
    }
    Ok(Redirect::to("/admin/boards"))
}

pub async fn board_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    // 디스크 파일(첨부·에디터 이미지)은 CASCADE 대상이 아니므로, 삭제 전에 잡큐에 적재해
    // 백그라운드 워커가 비동기로 지운다 (D-065). 게시물/댓글/첨부 행은 FK CASCADE로 삭제.
    crate::file_jobs::enqueue_for_boards(&state.pool, &[id]).await?;
    boards::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/boards"))
}

/// POST /admin/boards/bulk-delete — 선택한 게시판 일괄 삭제.
/// 단건 삭제와 동일하게 디스크 파일은 잡큐로 비동기 정리한다 (D-065).
pub async fn boards_bulk_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if !form.ids.is_empty() {
        crate::file_jobs::enqueue_for_boards(&state.pool, &form.ids).await?;
        boards::Entity::delete_many()
            .filter(boards::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/boards"))
}

// ----- 게시판 그룹 관리 -----

pub async fn groups(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Boards>) -> Result<Response> {
    let group_list = sqlx::query_as::<_, GroupRow>(
        r#"SELECT g.id, g.name, g.sort_order,
                  (SELECT COUNT(*) FROM boards b WHERE b.group_id = g.id) AS board_count
           FROM board_groups g ORDER BY g.sort_order, g.id"#,
    )
    .fetch_all(&state.pool)
    .await?;
    // 기본 언어를 뺀 나머지 언어의 이름 (D-244)
    let alt_langs: Vec<String> = crate::i18n::available()
        .into_iter()
        .filter(|l| *l != state.config.default_lang)
        .collect();
    let mut alts: Vec<(i64, Vec<(String, String)>)> = Vec::new();
    for g in &group_list {
        let saved = crate::handlers::localize::all_group_names(&state.pool, g.id).await?;
        alts.push((
            g.id,
            alt_langs
                .iter()
                .map(|l| (l.clone(), saved.get(l).cloned().unwrap_or_default()))
                .collect(),
        ));
    }
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("groups", &group_list);
    ctx.insert("group_alts", &alts.into_iter().collect::<std::collections::HashMap<_, _>>());
    ctx.insert("alt_langs", &alt_langs);
    Ok(render(&state, "admin/groups.html", &ctx)?.into_response())
}

#[derive(Serialize, sqlx::FromRow)]
struct GroupRow {
    id: i64,
    name: String,
    sort_order: i64,
    board_count: i64,
}

pub async fn group_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Form(form): Form<GroupForm>,
) -> Result<Redirect> {
    let name = form.name.trim();
    if !name.is_empty() {
        let created = board_groups::ActiveModel {
            name: Set(name.to_string()),
            sort_order: Set(form.sort_order.unwrap_or(0)),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
        for (lang, value) in form_translations(&form.tr) {
            crate::handlers::localize::save_group_name(&state.pool, created.id, &lang, &value)
                .await?;
        }
    }
    Ok(Redirect::to("/admin/groups"))
}

pub async fn group_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Path(id): Path<i64>,
    Form(form): Form<GroupForm>,
) -> Result<Redirect> {
    let name = form.name.trim();
    if !name.is_empty() {
        if let Some(group) = board_groups::Entity::find_by_id(id).one(&state.db).await? {
            let mut am: board_groups::ActiveModel = group.into();
            am.name = Set(name.to_string());
            am.sort_order = Set(form.sort_order.unwrap_or(0));
            am.update(&state.db).await?;
            for (lang, value) in form_translations(&form.tr) {
                crate::handlers::localize::save_group_name(&state.pool, id, &lang, &value).await?;
            }
        }
    }
    Ok(Redirect::to("/admin/groups"))
}

pub async fn group_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    // 그룹 삭제 시 소속 게시판은 group_id가 NULL(기타)로 남는다 (ON DELETE SET NULL)
    board_groups::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/groups"))
}

// POST /admin/groups/bulk-delete — 소속 게시판은 group_id가 NULL로 남는다(FK SET NULL).
bulk_delete_handler!(groups_bulk_delete, board_groups::Entity, board_groups::Column, Capability::Boards, "/admin/groups");

// ----- 메뉴 관리 -----

pub async fn menus_page(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Settings>) -> Result<Response> {
    let all = menus::Entity::find()
        .order_by_asc(menus::Column::SortOrder)
        .order_by_asc(menus::Column::Id)
        .all(&state.db)
        .await?;
    // 트리 순서로 평탄화: 상위 → 그 하위들, 깊이(depth) 포함 (D-050 관리 목록)
    #[derive(Serialize)]
    struct MenuRow {
        id: i64,
        title: String,
        url: String,
        sort_order: i64,
        parent_id: Option<i64>,
        depth: i64,
        /// 기본 언어를 뺀 나머지 언어의 제목 (D-244). `title` 자체가 기본 언어의 값이다.
        alt: Vec<(String, String)>,
    }
    let row = |m: &menus::Model, depth: i64, alt: Vec<(String, String)>| MenuRow {
        id: m.id,
        title: m.title.clone(),
        url: m.url.clone(),
        sort_order: m.sort_order,
        parent_id: m.parent_id,
        depth,
        alt,
    };
    // 기본 언어는 원본(title)이 담당하므로 입력칸을 만들지 않는다 — 두 곳에 같은 값을
    // 두면 어느 쪽이 진짜인지 알 수 없게 된다.
    let alt_langs: Vec<String> = crate::i18n::available()
        .into_iter()
        .filter(|l| *l != state.config.default_lang)
        .collect();
    let mut alts: std::collections::HashMap<i64, Vec<(String, String)>> = Default::default();
    for m in &all {
        let saved = crate::handlers::localize::all_menu_titles(&state.pool, m.id).await?;
        alts.insert(
            m.id,
            alt_langs
                .iter()
                .map(|l| (l.clone(), saved.get(l).cloned().unwrap_or_default()))
                .collect(),
        );
    }
    let alt_of = |id: i64| alts.get(&id).cloned().unwrap_or_default();
    let mut menu_rows: Vec<MenuRow> = Vec::new();
    for top in all.iter().filter(|m| m.parent_id.is_none()) {
        menu_rows.push(row(top, 0, alt_of(top.id)));
        for child in all.iter().filter(|m| m.parent_id == Some(top.id)) {
            menu_rows.push(row(child, 1, alt_of(child.id)));
        }
    }
    // 안전망: 부모가 사라진 고아 항목도 최상위로 노출(누락 방지)
    for m in &all {
        if !menu_rows.iter().any(|r| r.id == m.id) {
            menu_rows.push(row(m, 0, alt_of(m.id)));
        }
    }
    // 상위 메뉴 후보 = 최상위 메뉴만 (2뎁스 유지)
    let top_menus = menus::Entity::find()
        .filter(menus::Column::ParentId.is_null())
        .order_by_asc(menus::Column::SortOrder)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("menu_list", &menu_rows);
    ctx.insert("top_menus", &top_menus);
    ctx.insert("alt_langs", &alt_langs);
    Ok(render(&state, "admin/menus.html", &ctx)?.into_response())
}

/// 상위 메뉴 문자열 → 검증된 parent_id. 빈 값/자기자신/비최상위는 None(=최상위) (D-050, 2뎁스 유지)
async fn resolve_menu_parent(state: &AppState, raw: &str, self_id: Option<i64>) -> Result<Option<i64>> {
    let Some(pid) = raw.trim().parse::<i64>().ok() else {
        return Ok(None);
    };
    if Some(pid) == self_id {
        return Ok(None);
    }
    match menus::Entity::find_by_id(pid).one(&state.db).await? {
        Some(p) if p.parent_id.is_none() => Ok(Some(pid)),
        _ => Ok(None),
    }
}

pub async fn menu_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<MenuForm>,
) -> Result<Redirect> {
    let title = form.title.trim();
    let url = form.url.trim();
    if !title.is_empty() && !url.is_empty() {
        let parent_id = resolve_menu_parent(&state, &form.parent, None).await?;
        let created = menus::ActiveModel {
            title: Set(title.to_string()),
            url: Set(url.to_string()),
            sort_order: Set(form.sort_order.unwrap_or(0)),
            parent_id: Set(parent_id),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
        for (lang, value) in form_translations(&form.tr) {
            crate::handlers::localize::save_menu_title(&state.pool, created.id, &lang, &value)
                .await?;
        }
    }
    Ok(Redirect::to("/admin/menus"))
}

pub async fn menu_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
    Form(form): Form<MenuForm>,
) -> Result<Redirect> {
    let title = form.title.trim();
    let url = form.url.trim();
    if !title.is_empty() && !url.is_empty() {
        if let Some(menu) = menus::Entity::find_by_id(id).one(&state.db).await? {
            // 자식이 있는 메뉴는 다시 하위로 만들 수 없다(3뎁스 방지)
            let has_children = menus::Entity::find()
                .filter(menus::Column::ParentId.eq(id))
                .count(&state.db)
                .await?
                > 0;
            let parent_id = if has_children {
                None
            } else {
                resolve_menu_parent(&state, &form.parent, Some(id)).await?
            };
            let mut am: menus::ActiveModel = menu.into();
            am.title = Set(title.to_string());
            am.url = Set(url.to_string());
            am.sort_order = Set(form.sort_order.unwrap_or(0));
            am.parent_id = Set(parent_id);
            am.update(&state.db).await?;
            for (lang, value) in form_translations(&form.tr) {
                crate::handlers::localize::save_menu_title(&state.pool, id, &lang, &value).await?;
            }
        }
    }
    Ok(Redirect::to("/admin/menus"))
}

pub async fn menu_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    menus::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/menus"))
}

/// POST /admin/menus/{id}/move/{dir} — 형제(같은 상위) 메뉴 사이에서 위/아래로 이동.
/// 이동 후 형제들의 sort_order를 0,1,2…로 재부여해 결정적으로 반영(동일값 문제 회피).
pub async fn menu_move(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    Path((id, dir)): Path<(i64, String)>,
) -> Result<Redirect> {
    let Some(menu) = menus::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/menus"));
    };
    // 같은 상위(최상위면 parent_id IS NULL)의 형제들을 표시 순서대로 로드
    let mut q = menus::Entity::find();
    q = match menu.parent_id {
        Some(pid) => q.filter(menus::Column::ParentId.eq(pid)),
        None => q.filter(menus::Column::ParentId.is_null()),
    };
    let mut siblings = q
        .order_by_asc(menus::Column::SortOrder)
        .order_by_asc(menus::Column::Id)
        .all(&state.db)
        .await?;
    let Some(idx) = siblings.iter().position(|m| m.id == id) else {
        return Ok(Redirect::to("/admin/menus"));
    };
    let target = match dir.as_str() {
        "up" if idx > 0 => idx - 1,
        "down" if idx + 1 < siblings.len() => idx + 1,
        _ => return Ok(Redirect::to("/admin/menus")), // 가장자리 등 → 변화 없음
    };
    siblings.swap(idx, target);
    // 형제 전체에 1,2,3… 순차 표시순서 부여(바뀐 행만). 1-기반이라 "표시순서"로 자연스럽다.
    // sqlx UPDATE는 대상이 사라져도(0건) 오류 없이 넘어가 동시 삭제 등에 견고
    // (ActiveModel::update의 RecordNotUpdated 회피).
    for (i, m) in siblings.iter().enumerate() {
        let pos = i as i64 + 1;
        if m.sort_order != pos {
            sqlx::query("UPDATE menus SET sort_order = $1 WHERE id = $2")
                .bind(pos)
                .bind(m.id)
                .execute(&state.pool)
                .await?;
        }
    }
    Ok(Redirect::to("/admin/menus"))
}

// POST /admin/menus/bulk-delete — 선택한 메뉴 일괄 삭제 (하위 메뉴는 FK CASCADE).
bulk_delete_handler!(menus_bulk_delete, menus::Entity, menus::Column, Capability::Settings, "/admin/menus");


#[cfg(test)]
mod tests {
    use super::resolve_audience;
    use crate::domain::board_audience::{SITE, STAFF};

    /// 이 규칙은 실제로 한 번 깨졌다 — 폼이 audience 를 안 보내자 "site 가 아니면 닫힘"
    /// 규칙이 그대로 적용돼 **공개 게시판이 관리자 전용으로 뒤집혔다**. 양방향 모두 막는다.
    #[test]
    fn missing_field_changes_nothing() {
        assert_eq!(resolve_audience(None, SITE), SITE);
        assert_eq!(resolve_audience(None, STAFF), STAFF);
    }

    #[test]
    fn explicit_value_switches_both_ways() {
        assert_eq!(resolve_audience(Some("staff"), SITE), STAFF);
        assert_eq!(resolve_audience(Some("site"), STAFF), SITE);
        assert_eq!(resolve_audience(Some(" staff "), SITE), STAFF);
    }

    #[test]
    fn unknown_value_keeps_the_current_setting() {
        assert_eq!(resolve_audience(Some("secret"), SITE), SITE);
        assert_eq!(resolve_audience(Some(""), STAFF), STAFF);
        // 저장된 값이 손상돼 있으면 닫힘 쪽으로 정규화된다(유출 방지, Audience::parse 규칙)
        assert_eq!(resolve_audience(None, "garbage"), STAFF);
    }
}
