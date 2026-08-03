use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::auth::{current_user, has_cap, CurrentUser};
use crate::domain::access::Capability;
use crate::error::Result;
use crate::AppState;
use crate::handlers::{page_context, render};
use super::*;

/// 읽기 스코프 — 회원 셀프서비스(`/developer/apps`)에서 생성 즉시 활성.
const READ_SCOPES: [&str; 6] = ["board:read", "wiki:read", "shop:read", "search:read", "reserve:read", "book:read"];
/// 쓰기 스코프는 관리자 승인을 거친다(`pending_scopes`) — 그래도 회원이 **요청**은 할 수 있다.
const WRITE_SCOPES: [&str; 2] = ["board:write", "shop:order"];
/// 채팅 스코프 (D-169) — 회원 셀프서비스에는 **선택지 자체가 없다** (D-207).
///
/// OAuth 동의는 승인하는 그 한 사람의 것인데, 채팅에서 읽히는 것은 그 사람과 상대방
/// **둘의 대화**다. B 가 동의하면 A 와 B 의 1:1 대화가 서드파티 앱으로 나가는데 A 는
/// 동의한 적이 없다 — 게시판(원래 공개)·주문(본인 것)과 달리 "내 데이터"가 남의 데이터와
/// 분리되지 않는다. `WRITE_SCOPES` 처럼 승인 대기로도 두지 않는 이유: 관리자의 승인 실수
/// 한 번이면 열리는 문을 남기지 않기 위해서다. `/admin/api/apps`(관리자 전용, 아래)에서만
/// 이 스코프로 앱을 만들 수 있다.
const MESSAGE_SCOPES: [&str; 2] = ["message:read", "message:write"];
const MAX_APPS_PER_USER: i64 = 10;

#[derive(Serialize, sqlx::FromRow)]
struct AppRow {
    id: i64,
    client_id: String,
    name: String,
    description: String,
    scopes: String,
    pending_scopes: String,
    write_mode: String,
    is_active: bool,
    created_at: DateTime<Utc>,
    #[sqlx(default)]
    owner_name: Option<String>,
    #[sqlx(default)]
    calls: i64,
    #[sqlx(default)]
    errors: i64,
}

/// 개발자 앱 목록 페이지 렌더 (생성/회전 결과·에러 표시 공용).
async fn developer_render(
    state: &AppState,
    session: &Session,
    user: &Option<CurrentUser>,
    error: Option<&str>,
    new: Option<(&str, &str)>,
) -> Result<Response> {
    let uid = user.as_ref().map(|u| u.id).unwrap_or(0);
    let apps = sqlx::query_as::<_, AppRow>(
        "SELECT id, client_id, name, description, scopes, pending_scopes, write_mode, is_active, created_at,
                (SELECT COUNT(*) FROM api_request_log l WHERE l.client_id = api_clients.id) AS calls,
                (SELECT COUNT(*) FROM api_request_log l WHERE l.client_id = api_clients.id AND l.status >= 400) AS errors
         FROM api_clients WHERE owner_user_id = $1 ORDER BY id DESC",
    )
    .bind(uid)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(state, session, user).await?;
    ctx.insert("apps", &apps);
    ctx.insert("read_scopes", &READ_SCOPES);
    ctx.insert("write_scopes", &WRITE_SCOPES);
    if let Some(e) = error {
        ctx.insert("error", e);
    }
    if let Some((cid, secret)) = new {
        ctx.insert("new_client_id", cid);
        ctx.insert("new_secret", secret);
    }
    Ok(render(state, "developer/apps.html", &ctx)?.into_response())
}

/// GET /developer/apps — 내 앱 목록 + 생성 폼
pub async fn developer_apps(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if user.is_none() {
        return Ok(Redirect::to("/login").into_response());
    }
    developer_render(&state, &session, &user, None, None).await
}

#[derive(Deserialize)]
pub struct CreateAppForm {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub scopes: Vec<String>,
}

/// POST /developer/apps — 앱 생성. 읽기 스코프 즉시, 쓰기 스코프는 pending(관리자 승인).
pub async fn developer_create(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<CreateAppForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user.clone() else {
        return Ok(Redirect::to("/login").into_response());
    };
    let name = form.name.trim();
    if name.is_empty() {
        return developer_render(&state, &session, &user, Some("Please enter an app name."), None).await;
    }
    let (cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM api_clients WHERE owner_user_id = $1")
        .bind(u.id)
        .fetch_one(&state.pool)
        .await?;
    if cnt >= MAX_APPS_PER_USER {
        return developer_render(&state, &session, &user, Some("App count limit exceeded."), None).await;
    }
    let granted: Vec<&str> = form.scopes.iter().map(String::as_str).filter(|s| READ_SCOPES.contains(s)).collect();
    let pending: Vec<&str> = form.scopes.iter().map(String::as_str).filter(|s| WRITE_SCOPES.contains(s)).collect();
    let client_id = rand_token("rbc");
    let secret = rand_token("rbs");
    let Ok(hash) = crate::pwhash::hash(&secret).await else {
        return developer_render(&state, &session, &user, Some("An error occurred while creating the app."), None).await;
    };
    sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, owner_user_id, name, description, scopes, pending_scopes)
         VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(&client_id)
    .bind(&hash)
    .bind(u.id)
    .bind(name)
    .bind(form.description.trim())
    .bind(granted.join(" "))
    .bind(pending.join(" "))
    .execute(&state.pool)
    .await?;
    developer_render(&state, &session, &user, None, Some((client_id.as_str(), secret.as_str()))).await
}

/// POST /developer/apps/{id}/delete
pub async fn developer_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user else {
        return Ok(Redirect::to("/login"));
    };
    sqlx::query("DELETE FROM api_clients WHERE id = $1 AND owner_user_id = $2")
        .bind(id)
        .bind(u.id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/developer/apps"))
}

/// POST /developer/apps/{id}/rotate — 시크릿 재발급(이전 시크릿은 prev로 보존, 무중단)
pub async fn developer_rotate(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user.clone() else {
        return Ok(Redirect::to("/login").into_response());
    };
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT client_id, secret_hash FROM api_clients WHERE id = $1 AND owner_user_id = $2",
    )
    .bind(id)
    .bind(u.id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((client_id, cur_hash)) = row else {
        return Ok(Redirect::to("/developer/apps").into_response());
    };
    let secret = rand_token("rbs");
    let Ok(hash) = crate::pwhash::hash(&secret).await else {
        return developer_render(&state, &session, &user, Some("An error occurred during reissue."), None).await;
    };
    sqlx::query("UPDATE api_clients SET secret_hash = $1, secret_hash_prev = $2 WHERE id = $3")
        .bind(&hash)
        .bind(&cur_hash)
        .bind(id)
        .execute(&state.pool)
        .await?;
    developer_render(&state, &session, &user, None, Some((client_id.as_str(), secret.as_str()))).await
}

fn is_api_admin(user: &Option<CurrentUser>) -> bool {
    user.as_ref().map(|u| u.is_admin).unwrap_or(false) || has_cap(user, Capability::Api)
}

/// GET /admin/api — 전체 앱 오버사이트
pub async fn admin_api(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if !is_api_admin(&user) {
        return Ok(Redirect::to("/").into_response());
    }
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM api_clients a WHERE ($1 = '' OR a.name ILIKE $2 OR a.client_id ILIKE $2)",
    )
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let apps = sqlx::query_as::<_, AppRow>(
        "SELECT a.id, a.client_id, a.name, a.description, a.scopes, a.pending_scopes, a.write_mode,
                a.is_active, a.created_at, u.nickname AS owner_name
         FROM api_clients a LEFT JOIN users u ON u.id = a.owner_user_id
         WHERE ($1 = '' OR a.name ILIKE $2 OR a.client_id ILIKE $2)
         ORDER BY a.id DESC LIMIT $3 OFFSET $4",
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("apps", &apps);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/api.html", &ctx)?.into_response())
}

/// POST /admin/api/{id}/approve — 대기 중인 쓰기 스코프 승인(merge)
pub async fn admin_api_approve(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    if !is_api_admin(&user) {
        return Ok(Redirect::to("/"));
    }
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT scopes, pending_scopes FROM api_clients WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    if let Some((scopes, pending)) = row {
        let mut all: Vec<String> = scopes.split_whitespace().map(String::from).collect();
        for s in pending.split_whitespace() {
            if !all.iter().any(|x| x == s) {
                all.push(s.to_string());
            }
        }
        sqlx::query("UPDATE api_clients SET scopes = $1, pending_scopes = '' WHERE id = $2")
            .bind(all.join(" "))
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/api"))
}

/// POST /admin/api/{id}/toggle — 활성/정지 전환
pub async fn admin_api_toggle(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    if !is_api_admin(&user) {
        return Ok(Redirect::to("/"));
    }
    sqlx::query("UPDATE api_clients SET is_active = NOT is_active WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/api"))
}

// ───────────────────── 채팅 스코프 앱 생성 (관리자 전용, D-207) ─────────────────────
//
// `/developer/apps`(회원 셀프서비스)와 나란한 화면이지만 이 화면에서만 `message:*` 를
// 고를 수 있다. 관리자의 생성 행위 자체가 승인이므로 `pending_scopes` 단계가 없다 —
// 고른 스코프는 채팅 포함 전부 즉시 활성.

/// 관리자 앱 생성 화면 렌더 (생성 결과·에러 표시 공용) — `developer_render` 와 같은 골격,
/// 스코프 목록에 `message_scopes` 가 더해진다.
async fn admin_api_apps_render(
    state: &AppState,
    session: &Session,
    user: &Option<CurrentUser>,
    error: Option<&str>,
    new: Option<(&str, &str)>,
) -> Result<Response> {
    let uid = user.as_ref().map(|u| u.id).unwrap_or(0);
    // 이 관리자가 만든 앱만 — 전체 앱은 이미 /admin/api(오버사이트)에서 본다.
    let apps = sqlx::query_as::<_, AppRow>(
        "SELECT id, client_id, name, description, scopes, pending_scopes, write_mode, is_active, created_at,
                (SELECT COUNT(*) FROM api_request_log l WHERE l.client_id = api_clients.id) AS calls,
                (SELECT COUNT(*) FROM api_request_log l WHERE l.client_id = api_clients.id AND l.status >= 400) AS errors
         FROM api_clients WHERE owner_user_id = $1 ORDER BY id DESC",
    )
    .bind(uid)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(state, session, user).await?;
    ctx.insert("apps", &apps);
    ctx.insert("read_scopes", &READ_SCOPES);
    ctx.insert("write_scopes", &WRITE_SCOPES);
    ctx.insert("message_scopes", &MESSAGE_SCOPES);
    if let Some(e) = error {
        ctx.insert("error", e);
    }
    if let Some((cid, secret)) = new {
        ctx.insert("new_client_id", cid);
        ctx.insert("new_secret", secret);
    }
    Ok(render(state, "admin/api_apps.html", &ctx)?.into_response())
}

/// GET /admin/api/apps — 관리자 전용 앱 생성 화면.
pub async fn admin_api_apps(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if !is_api_admin(&user) {
        return Ok(Redirect::to("/").into_response());
    }
    admin_api_apps_render(&state, &session, &user, None, None).await
}

/// POST /admin/api/apps — 관리자 전용 앱 생성. 고른 스코프(채팅 포함) 전부 즉시 활성.
pub async fn admin_api_apps_create(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<CreateAppForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if !is_api_admin(&user) {
        return Ok(Redirect::to("/").into_response());
    }
    let u = user.clone().expect("is_api_admin 이 참이면 세션 사용자가 있다");
    let name = form.name.trim();
    if name.is_empty() {
        return admin_api_apps_render(&state, &session, &user, Some("Please enter an app name."), None).await;
    }
    let granted: Vec<&str> = form
        .scopes
        .iter()
        .map(String::as_str)
        .filter(|s| READ_SCOPES.contains(s) || WRITE_SCOPES.contains(s) || MESSAGE_SCOPES.contains(s))
        .collect();
    let client_id = rand_token("rbc");
    let secret = rand_token("rbs");
    let Ok(hash) = crate::pwhash::hash(&secret).await else {
        return admin_api_apps_render(&state, &session, &user, Some("An error occurred while creating the app."), None)
            .await;
    };
    sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, owner_user_id, name, description, scopes)
         VALUES($1,$2,$3,$4,$5,$6)",
    )
    .bind(&client_id)
    .bind(&hash)
    .bind(u.id)
    .bind(name)
    .bind(form.description.trim())
    .bind(granted.join(" "))
    .execute(&state.pool)
    .await?;
    admin_api_apps_render(&state, &session, &user, None, Some((client_id.as_str(), secret.as_str()))).await
}

// ───────────────────── 쓰기 엔드포인트 (Phase 2b) ─────────────────────

/// GET /developer/docs — 사람용 빠른 시작 문서.
pub async fn developer_docs(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let ctx = page_context(&state, &session, &user).await?;
    Ok(render(&state, "developer/docs.html", &ctx)?.into_response())
}

// ───────────────────── 웹훅 (Phase 3a) ─────────────────────

