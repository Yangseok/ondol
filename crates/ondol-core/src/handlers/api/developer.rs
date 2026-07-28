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

const READ_SCOPES: [&str; 7] = [
    "board:read",
    "wiki:read",
    "shop:read",
    "search:read",
    "reserve:read",
    "book:read",
    // 채팅 조회 (D-169) — 사용자 위임 토큰에서만 동작한다(앱 토큰에는 "나"가 없다).
    "message:read",
];
/// 쓰기 스코프는 관리자 승인을 거친다(`pending_scopes`) — 채팅 전송도 같은 취급이다.
const WRITE_SCOPES: [&str; 3] = ["board:write", "shop:order", "message:write"];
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

// ───────────────────── 쓰기 엔드포인트 (Phase 2b) ─────────────────────

/// GET /developer/docs — 사람용 빠른 시작 문서.
pub async fn developer_docs(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let ctx = page_context(&state, &session, &user).await?;
    Ok(render(&state, "developer/docs.html", &ctx)?.into_response())
}

// ───────────────────── 웹훅 (Phase 3a) ─────────────────────

