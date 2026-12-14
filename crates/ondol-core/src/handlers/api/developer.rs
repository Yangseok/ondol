use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::auth::{current_user, CurrentUser};
use crate::error::Result;
use crate::AppState;
use crate::handlers::guard::{caps, RequireCap};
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

/// 앱 목록 + 생성 폼 렌더 (생성/회전 결과·에러 표시 공용) — 개발자 화면과 관리자 화면이
/// 같은 골격이다(D-286): 다른 것은 템플릿과, 관리자에게만 열리는 `message_scopes` 뿐이다.
async fn render_apps(
    state: &AppState,
    session: &Session,
    user: &Option<CurrentUser>,
    error: Option<&str>,
    new: Option<(&str, &str)>,
    admin: bool,
) -> Result<Response> {
    let uid = user.as_ref().map(|u| u.id).unwrap_or(0);
    // 이 사용자가 만든 앱만 — 전체 앱은 /admin/api(오버사이트)에서 본다.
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
    if admin {
        ctx.insert("message_scopes", &MESSAGE_SCOPES);
    }
    if let Some(e) = error {
        ctx.insert("error", e);
    }
    let has_secret = new.is_some();
    if let Some((cid, secret)) = new {
        ctx.insert("new_client_id", cid);
        ctx.insert("new_secret", secret);
    }
    let template = if admin { "admin/api_apps.html" } else { "developer/apps.html" };
    let res = render(state, template, &ctx)?.into_response();
    Ok(if has_secret { no_store(res) } else { res })
}

/// GET /developer/apps — 내 앱 목록 + 생성 폼
pub async fn developer_apps(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user.as_ref() else {
        return Ok(Redirect::to("/login").into_response());
    };
    // 생성·재발급 POST 가 남긴 시크릿을 한 번만 보여 준다 (PRG, D-307)
    let once = take_once_secret(&session, u.id, "app").await?;
    let new = once.as_ref().map(|(cid, s)| (cid.as_str(), s.as_str()));
    render_apps(&state, &session, &user, None, new, false).await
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
        return render_apps(&state, &session, &user, Some("Please enter an app name."), None, false).await;
    }
    let (cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM api_clients WHERE owner_user_id = $1")
        .bind(u.id)
        .fetch_one(&state.pool)
        .await?;
    if cnt >= MAX_APPS_PER_USER {
        return render_apps(&state, &session, &user, Some("App count limit exceeded."), None, false).await;
    }
    let granted: Vec<&str> = form.scopes.iter().map(String::as_str).filter(|s| READ_SCOPES.contains(s)).collect();
    let pending: Vec<&str> = form.scopes.iter().map(String::as_str).filter(|s| WRITE_SCOPES.contains(s)).collect();
    let client_id = rand_token("rbc");
    let secret = rand_token("rbs");
    let Ok(hash) = crate::pwhash::hash(&secret).await else {
        return render_apps(&state, &session, &user, Some("An error occurred while creating the app."), None, false).await;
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
    // Post/Redirect/Get (D-307) — 응답에서 바로 그리면 새로고침이 POST 를 다시 보내 앱이 또 생긴다.
    put_once_secret(&session, u.id, "app", &client_id, &secret).await?;
    Ok(Redirect::to("/developer/apps").into_response())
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

/// 재발급 뒤 돌아갈 화면 — 관리자 앱 화면(`/admin/api/apps`)에서도 같은 엔드포인트를 쓴다.
#[derive(Deserialize, Default)]
pub struct RotateForm {
    /// "admin" 이면 관리자 화면으로. 그 밖의 값은 무시(열린 리다이렉트 없음 — 목적지는 고정 두 곳).
    #[serde(default)]
    pub from: String,
}

/// POST /developer/apps/{id}/rotate — 시크릿 재발급(이전 시크릿은 prev로 보존, 무중단)
pub async fn developer_rotate(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    axum::Form(form): axum::Form<RotateForm>,
) -> Result<Response> {
    let back = if form.from == "admin" { "/admin/api/apps" } else { "/developer/apps" };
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
        return Ok(Redirect::to(back).into_response());
    };
    let secret = rand_token("rbs");
    let Ok(hash) = crate::pwhash::hash(&secret).await else {
        return render_apps(&state, &session, &user, Some("An error occurred during reissue."), None, back != "/developer/apps").await;
    };
    sqlx::query("UPDATE api_clients SET secret_hash = $1, secret_hash_prev = $2 WHERE id = $3")
        .bind(&hash)
        .bind(&cur_hash)
        .bind(id)
        .execute(&state.pool)
        .await?;
    // PRG (D-307) — 새로고침이 재발급을 또 일으키면 방금 받은 시크릿이 prev 로 밀리고 그 전 것은 버려진다.
    put_once_secret(&session, u.id, "app", &client_id, &secret).await?;
    Ok(Redirect::to(back).into_response())
}

/// GET /admin/api — 전체 앱 오버사이트
pub async fn admin_api(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Api>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let user = Some(user);
    let q = params.q.unwrap_or_default().trim().to_string();
    let (apps, pager) = crate::handlers::search_page::<AppRow>(
        &state.pool,
        "SELECT COUNT(*) FROM api_clients a WHERE ($1 = '' OR a.name ILIKE $2 OR a.client_id ILIKE $2)",
        "SELECT a.id, a.client_id, a.name, a.description, a.scopes, a.pending_scopes, a.write_mode,
                a.is_active, a.created_at, u.nickname AS owner_name
         FROM api_clients a LEFT JOIN users u ON u.id = a.owner_user_id
         WHERE ($1 = '' OR a.name ILIKE $2 OR a.client_id ILIKE $2)
         ORDER BY a.id DESC LIMIT $3 OFFSET $4",
        &q,
        params.page,
    )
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
    _session: Session,
    _: RequireCap<caps::Api>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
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
    _session: Session,
    _: RequireCap<caps::Api>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE api_clients SET is_active = NOT is_active WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/api"))
}

// ───────────────────── 앱 설정: redirect_uri · 로그인 허용 그룹 · 동의 생략 (관리자, D-304·D-305) ─────────────────────
//
// 외부 앱이 Ondol 계정으로 로그인하려면(authorization code) redirect_uri 가 등록돼 있어야 하고,
// 직원 전용 앱이면 로그인 허용 그룹을 지정한다. 둘 다 관리자가 앱마다 정한다.

#[derive(Serialize, sqlx::FromRow)]
struct LoginGroupOpt {
    id: i64,
    name: String,
    rank: i64,
    checked: bool,
}

async fn render_app_settings(
    state: &AppState,
    session: &Session,
    user: CurrentUser,
    id: i64,
    error: Option<String>,
    // 저장 실패로 다시 그릴 때 관리자가 보낸 값 (redirect_uri 원문, 동의 생략)
    echo: Option<(&str, bool)>,
    saved: bool,
) -> Result<Response> {
    let app: Option<(i64, String, String, String, bool)> =
        sqlx::query_as("SELECT id, client_id, name, redirect_uris, skip_consent FROM api_clients WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let Some((app_id, client_id, name, redirects, saved_skip)) = app else {
        return Ok(Redirect::to("/admin/api").into_response());
    };
    let groups = sqlx::query_as::<_, LoginGroupOpt>(
        r#"SELECT g.id, g.name, g.rank,
                  EXISTS(SELECT 1 FROM api_client_login_groups l WHERE l.client_id = $1 AND l.group_id = g.id) AS checked
           FROM member_groups g ORDER BY g.sort_order, g.rank, g.id"#,
    )
    .bind(app_id)
    .fetch_all(&state.pool)
    .await?;
    // 저장 실패로 다시 그릴 때는 관리자가 친 값을 그대로 돌려준다(고쳐서 다시 보내게).
    let redirect_text = echo
        .map(|(t, _)| t.to_string())
        .unwrap_or_else(|| redirects.split_whitespace().collect::<Vec<_>>().join("\n"));
    let mut ctx = page_context(state, session, &Some(user)).await?;
    ctx.insert("app_id", &app_id);
    ctx.insert("app_client_id", &client_id);
    ctx.insert("app_name", &name);
    ctx.insert("redirect_text", &redirect_text);
    ctx.insert("groups", &groups);
    ctx.insert("skip_consent", &echo.map_or(saved_skip, |(_, k)| k));
    if let Some(e) = error {
        ctx.insert("error", &e);
    }
    ctx.insert("saved", &saved);
    Ok(render(state, "admin/api_app_settings.html", &ctx)?.into_response())
}

/// GET /admin/api/{id}/settings — 앱의 redirect_uri·로그인 허용 그룹.
pub async fn admin_api_settings(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Api>,
    Path(id): Path<i64>,
    axum::extract::Query(q): axum::extract::Query<SavedQuery>,
) -> Result<Response> {
    render_app_settings(&state, &session, user, id, None, None, q.saved.is_some()).await
}

#[derive(Deserialize)]
pub struct SavedQuery {
    pub saved: Option<String>,
}

#[derive(Deserialize)]
pub struct AppSettingsForm {
    #[serde(default)]
    pub redirect_uris: String,
    #[serde(default)]
    pub login_groups: Vec<i64>,
    /// 동의 생략 (D-305) — 체크박스라 꺼지면 칸 자체가 오지 않는다.
    #[serde(default)]
    pub skip_consent: Option<String>,
}

/// POST /admin/api/{id}/settings — 저장. redirect_uri 하나라도 틀리면 아무것도 바꾸지 않는다.
pub async fn admin_api_settings_save(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Api>,
    Path(id): Path<i64>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<AppSettingsForm>,
) -> Result<Response> {
    let skip = form.skip_consent.is_some();
    let redirects = match crate::domain::oauth::parse_redirect_uris(&form.redirect_uris) {
        Ok(v) => v,
        Err(bad) => {
            let lang = crate::handlers::ui_lang(&state, &session).await;
            let msg = crate::i18n::translate(&lang, "adm.api_redirect_invalid").replace("{uri}", &bad);
            return render_app_settings(&state, &session, user, id, Some(msg), Some((&form.redirect_uris, skip)), false).await;
        }
    };
    // 동의 생략은 기밀 클라이언트 + redirect_uri 등록 앱만 (D-305) — 공개 앱은 시크릿이 없어 남이 만든
    // 요청과 구별할 수 없다(RFC 6749 §10.2, RFC 9700 §4.1.1).
    let app: Option<(String, bool)> =
        sqlx::query_as("SELECT client_type, secret_hash <> '' FROM api_clients WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let Some((client_type, has_secret)) = app else {
        return Ok(Redirect::to("/admin/api").into_response());
    };
    if let Err(why) = crate::domain::oauth::skip_consent_setting(skip, &client_type, has_secret, redirects.len()) {
        use crate::domain::oauth::SkipConsentRejected;
        let key = match why {
            SkipConsentRejected::NotConfidential => "adm.api_skip_consent_not_confidential",
            SkipConsentRejected::NoRedirect => "adm.api_skip_consent_no_redirect",
        };
        let lang = crate::handlers::ui_lang(&state, &session).await;
        let msg = crate::i18n::translate(&lang, key);
        return render_app_settings(&state, &session, user, id, Some(msg), Some((&form.redirect_uris, skip)), false).await;
    }
    // redirect_uri 와 허용 그룹은 한 번에 바뀐다 — 반만 저장된 상태로 직원 전용 앱이 열리지 않게.
    let mut tx = state.pool.begin().await?;
    let updated = sqlx::query("UPDATE api_clients SET redirect_uris = $1, skip_consent = $2 WHERE id = $3")
        .bind(redirects.join(" "))
        .bind(skip)
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if updated == 0 {
        return Ok(Redirect::to("/admin/api").into_response());
    }
    sqlx::query("DELETE FROM api_client_login_groups WHERE client_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    // 고른 그룹이 **전부** 들어가야 저장한다. 그 사이 지워진 그룹(폼 변조 포함)을 조용히 빼면
    // 남은 행이 0개가 될 수 있고, 그러면 "행 없음 = 제한 없음"으로 직원 전용 앱이 모두에게 열린다.
    let mut wanted = form.login_groups.clone();
    wanted.sort_unstable();
    wanted.dedup();
    let inserted = sqlx::query(
        "INSERT INTO api_client_login_groups(client_id, group_id)
         SELECT $1, g.id FROM member_groups g WHERE g.id = ANY($2)",
    )
    .bind(id)
    .bind(&wanted)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted as usize != wanted.len() {
        tx.rollback().await?;
        let lang = crate::handlers::ui_lang(&state, &session).await;
        let msg = crate::i18n::translate(&lang, "adm.api_login_groups_stale");
        return render_app_settings(&state, &session, user, id, Some(msg), Some((&form.redirect_uris, skip)), false).await;
    }
    tx.commit().await?;
    Ok(Redirect::to(&format!("/admin/api/{id}/settings?saved=1")).into_response())
}

// ───────────────────── 채팅 스코프 앱 생성 (관리자 전용, D-207) ─────────────────────
//
// `/developer/apps`(회원 셀프서비스)와 나란한 화면이지만 이 화면에서만 `message:*` 를
// 고를 수 있다. 관리자의 생성 행위 자체가 승인이므로 `pending_scopes` 단계가 없다 —
// 고른 스코프는 채팅 포함 전부 즉시 활성.

/// GET /admin/api/apps — 관리자 전용 앱 생성 화면.
pub async fn admin_api_apps(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Api>,
) -> Result<Response> {
    let once = take_once_secret(&session, user.id, "app").await?;
    let new = once.as_ref().map(|(cid, s)| (cid.as_str(), s.as_str()));
    render_apps(&state, &session, &Some(user), None, new, true).await
}

/// POST /admin/api/apps — 관리자 전용 앱 생성. 고른 스코프(채팅 포함) 전부 즉시 활성.
pub async fn admin_api_apps_create(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Api>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<CreateAppForm>,
) -> Result<Response> {
    // 가드가 회원을 주입하므로 `expect("...면 세션 사용자가 있다")` 가 필요 없다 — 타입이 보장한다.
    let u = user.clone();
    let user = Some(user);
    let name = form.name.trim();
    if name.is_empty() {
        return render_apps(&state, &session, &user, Some("Please enter an app name."), None, true).await;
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
        return render_apps(&state, &session, &user, Some("An error occurred while creating the app."), None, true).await;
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
    // PRG (D-307) — 운영에서 새로고침으로 같은 앱이 두 번 만들어졌다.
    put_once_secret(&session, u.id, "app", &client_id, &secret).await?;
    Ok(Redirect::to("/admin/api/apps").into_response())
}

// ───────────────────── 쓰기 엔드포인트 (Phase 2b) ─────────────────────

/// GET /developer/docs — 사람용 빠른 시작 문서.
pub async fn developer_docs(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let ctx = page_context(&state, &session, &user).await?;
    Ok(render(&state, "developer/docs.html", &ctx)?.into_response())
}

// ───────────────────── 웹훅 (Phase 3a) ─────────────────────

