//! ⑤ 채널 계정 (§4-3) — `/admin/social/accounts`.
//!
//! **여기만 `Settings` 권한이다.** 작성·발행 권한(`Promo`)으로는 자격증명 화면에 닿지
//! 못한다 — 외주 마케터에게 회사 SNS 계정 비밀번호를 알려주는 상황을 구조로 없앤다.
//!
//! 계정 CRUD 는 유스케이스가 아니라 단순 CRUD 라 포트 뒤로 내리지 않는다(과설계 금지).
//! 다만 조작은 전부 감사 로그에 남는다 — 토큰을 쥔 조작이라 권한 부여와 같은 급이다(D-138).

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::flash_error;
use crate::domain::social;
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

/// 화면이 받아들이는 실패 사유.
const ACCOUNT_ERRORS: [&str; 7] =
    ["input", "webhook", "secret", "target", "test", "notfound", "kind"];

#[derive(Serialize, sqlx::FromRow)]
struct AccountRow {
    id: i64,
    kind: String,
    label: String,
    target: String,
    is_active: bool,
    needs_reauth: bool,
    last_error: String,
}

#[derive(Deserialize)]
pub struct AccountsQuery {
    pub error: Option<String>,
    pub tested: Option<String>,
    pub ok: Option<String>,
}

#[derive(Deserialize)]
pub struct AccountForm {
    pub kind: String,
    #[serde(default)]
    pub label: String,
    pub credential: String,
    #[serde(default)]
    pub target: String,
}

/// 채널 자격증명 조작을 감사 로그에 남긴다 (D-138).
async fn audit(state: &AppState, actor: &crate::auth::CurrentUser, op: &str, detail: &str) {
    crate::audit::record(
        state,
        actor,
        crate::audit::AuditEntry {
            action: crate::audit::AuditAction::SocialAccountChange,
            target_kind: "social_account",
            target_id: None,
            target_name: op,
            detail,
            ip: "",
        },
    )
    .await;
}

/// GET /admin/social/accounts — `Settings` 권한. 작성자는 열 수 없다(§4-3).
pub async fn page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Settings>,
    Query(q): Query<AccountsQuery>,
) -> Result<Response> {
    // 비활성 계정도 보여야 다시 켤 수 있다 — 그래서 `state.social()`의 활성 목록이 아니다.
    let rows = sqlx::query_as::<_, AccountRow>(
        "SELECT id, kind, label, target, is_active, needs_reauth, last_error
           FROM social_accounts ORDER BY id",
    )
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("accounts", &rows);
    // 자동 발행 채널 + Tier D 반자동 브리지 채널(D-260) 모두 이 드롭다운에서 고른다 —
    // create 가 둘 다 is_known_kind()로 받고, 화면 분기는 kind 값 하나로 충분하다.
    let kinds: Vec<&str> = social::KINDS.iter().chain(social::MANUAL_KINDS.iter()).copied().collect();
    ctx.insert("kinds", &kinds);
    ctx.insert("manual_kinds", &social::MANUAL_KINDS);
    // 자격증명을 저장할 수 없는 상태라면 등록 화면에서 미리 말해 준다 —
    // "저장했는데 발행이 안 된다"보다 낫다.
    ctx.insert("secret_missing", &state.config.app_secret.trim().is_empty());
    if let Some(e) = flash_error(q.error.as_deref(), &ACCOUNT_ERRORS) {
        ctx.insert("error", e);
    }
    ctx.insert("tested", &q.tested.is_some());
    ctx.insert("ok", &q.ok.is_some());
    Ok(render(&state, "admin/social_accounts.html", &ctx)?.into_response())
}

/// POST /admin/social/accounts — 채널 연결.
pub async fn create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::Settings>,
    Form(form): Form<AccountForm>,
) -> Result<Redirect> {
    let kind = form.kind.trim();
    let credential = form.credential.trim();
    if !social::is_known_kind(kind) || credential.is_empty() {
        return Ok(Redirect::to("/admin/social/accounts?error=input"));
    }
    // 디스코드는 URL 자체가 자격증명이고 사용자 입력이므로 등록 시 1차 검증한다.
    if kind == social::DISCORD
        && (!crate::socialpub::discord::is_discord_webhook(credential)
            || !crate::handlers::api::webhook_url_is_safe(credential).await)
    {
        return Ok(Redirect::to("/admin/social/accounts?error=webhook"));
    }
    if kind == social::TELEGRAM && form.target.trim().is_empty() {
        return Ok(Redirect::to("/admin/social/accounts?error=target"));
    }

    // 평문 저장은 하지 않는다(D-071). APP_SECRET 이 없으면 **저장 자체를 거부**한다 —
    // 조용히 평문으로 흐르면 암호화한다는 약속이 깨진다.
    let Ok(enc) = crate::crypto::encrypt(&state.config.app_secret, credential) else {
        return Ok(Redirect::to("/admin/social/accounts?error=secret"));
    };

    let label = if form.label.trim().is_empty() { kind } else { form.label.trim() };
    sqlx::query("INSERT INTO social_accounts (kind, label, credential, target) VALUES ($1, $2, $3, $4)")
        .bind(kind)
        .bind(label)
        .bind(&enc)
        .bind(form.target.trim())
        .execute(&state.pool)
        .await?;
    audit(&state, &user, "add", kind).await;
    Ok(Redirect::to("/admin/social/accounts?ok=1"))
}

/// POST /admin/social/accounts/{id}/delete
pub async fn delete(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM social_accounts WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    audit(&state, &user, "delete", &id.to_string()).await;
    Ok(Redirect::to("/admin/social/accounts"))
}

/// POST /admin/social/accounts/{id}/toggle
pub async fn toggle(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_accounts SET is_active = NOT is_active WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social/accounts"))
}

/// POST /admin/social/accounts/{id}/test — 실제로 한 건 보내 본다.
///
/// "저장은 됐는데 진짜 되는지 모르겠다"를 없애는 버튼이다. 발행 큐를 거치지 않고
/// 즉시 호출하므로 결과를 바로 보여줄 수 있다.
pub async fn test(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT kind, credential, target FROM social_accounts WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let Some((kind, credential, target)) = row else {
        return Ok(Redirect::to("/admin/social/accounts?error=notfound"));
    };
    let Some(adapter) = crate::socialpub::adapter(&kind) else {
        return Ok(Redirect::to("/admin/social/accounts?error=kind"));
    };
    let Ok(credential) = crate::crypto::decrypt(&state.config.app_secret, &credential) else {
        return Ok(Redirect::to("/admin/social/accounts?error=secret"));
    };

    // 이 메시지를 실제로 받는 사람은 **버튼을 누른 운영자**다(자기 채널로 보내 확인한다).
    // 기본 언어로 고정하면 영어/일본어로 쓰는 운영자가 한국어 테스트 메시지를 받는다 —
    // 메일이 "보낸 사람의 언어"를 쓰는 것(D-151)과 같은 이유로 UI 언어를 따른다.
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let msg = crate::i18n::translate(&ui, "social.test_message");
    // 이미지 없이 테스트한다 — 인스타그램은 이미지가 필수라 테스트 발송이 그 사실을
    // 그대로 알려준다("이미지 필요" 오류가 뜨면 그게 곧 정상 동작 확인이다, D-259).
    let result = adapter.publish(&state.http, &credential, &target, &msg, None).await;
    let redirect = match result {
        Ok(_) => {
            sqlx::query(
                "UPDATE social_accounts SET needs_reauth = FALSE, last_error = '' WHERE id = $1",
            )
            .bind(id)
            .execute(&state.pool)
            .await?;
            "/admin/social/accounts?tested=1"
        }
        Err(e) => {
            sqlx::query("UPDATE social_accounts SET last_error = $2 WHERE id = $1")
                .bind(id)
                .bind(&e.detail)
                .execute(&state.pool)
                .await?;
            "/admin/social/accounts?error=test"
        }
    };
    audit(&state, &user, "test", &kind).await;
    Ok(Redirect::to(redirect))
}
