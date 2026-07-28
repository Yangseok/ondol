//! 설치 마법사 (D-124) — 최초 기동 시 브라우저에서 초기 설정을 마친다.
//!
//! 발동 조건: 시드가 admin 비밀번호를 **랜덤 생성**한 최초 기동만
//! (`site_settings.setup_pending='1'`, `ADMIN_INITIAL_PASSWORD` 명시 시 미발동 — 운영자가
//! 의도적으로 구성한 것으로 본다). 대기 중에는 `setup_guard`가 전 요청을 `/setup`으로
//! 돌리고, 제출은 **콘솔에 출력된 초기 비밀번호**로 인증한다(공개 서버 선점 탈취 방지, D-027).
//! 완료 시 admin 새 비밀번호·사이트명 저장 후 자동 로그인 → `/admin`.

use std::sync::atomic::Ordering;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::Deserialize;
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::users;
use crate::error::Result;
use crate::AppState;

use super::{page_context, render, setting_value, ui_lang};

/// 설치 마법사 대기 중 전 요청을 `/setup`으로 유도하는 미들웨어.
/// 플래그는 인메모리 원자(AppState.setup_pending)라 요청마다 DB를 조회하지 않는다.
pub async fn setup_guard(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if state.setup_pending.load(Ordering::Relaxed) {
        let p = req.uri().path();
        let exempt = p.starts_with("/setup")
            || p.starts_with("/static")
            || p.starts_with("/uploads")
            || p.starts_with("/lang/") // 마법사 화면에서도 언어 전환(D-093) 허용
            || p == "/health"
            || p == "/metrics"
            || p == "/favicon.ico";
        if !exempt {
            return Redirect::to("/setup").into_response();
        }
    }
    next.run(req).await
}

#[derive(Deserialize)]
struct SetupForm {
    initial_password: String,
    site_name: String,
    #[serde(default)]
    site_description: String,
    new_password: String,
    new_password2: String,
}

async fn setup_ctx(state: &AppState, session: &Session) -> Result<tera::Context> {
    let user = current_user(&state.db, session).await?;
    let mut ctx = page_context(state, session, &user).await?;
    ctx.insert("setup_site_name", &setting_value(state, "site_name", "").await?);
    ctx.insert("setup_site_description", &setting_value(state, "site_description", "").await?);
    Ok(ctx)
}

async fn setup_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    if !state.setup_pending.load(Ordering::Relaxed) {
        return Ok(Redirect::to("/").into_response());
    }
    let ctx = setup_ctx(&state, &session).await?;
    Ok(render(&state, "setup.html", &ctx)?.into_response())
}

async fn setup_submit(
    State(state): State<AppState>,
    session: Session,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Form(form): Form<SetupForm>,
) -> Result<Response> {
    if !state.setup_pending.load(Ordering::Relaxed) {
        return Ok(Redirect::to("/").into_response());
    }
    let lang = ui_lang(&state, &session).await;

    // 입력값을 보존한 채 오류를 재렌더한다 (초기/새 비밀번호는 보존하지 않음)
    let fail = |key: &str, ctx: &mut tera::Context| -> Result<Response> {
        ctx.insert("error", &crate::i18n::translate(&lang, key));
        ctx.insert("setup_site_name", &form.site_name);
        ctx.insert("setup_site_description", &form.site_description);
        Ok(render(&state, "setup.html", ctx)?.into_response())
    };

    // 마법사가 대기 중이면 시드가 만든 admin 계정이 반드시 존재한다
    let Some(admin) = users::Entity::find()
        .filter(users::Column::Username.eq("admin"))
        .one(&state.db)
        .await?
    else {
        return Ok(Redirect::to("/").into_response());
    };

    // 무차별 대입 완화 (D-152) — 마법사 대기 중에는 전 요청이 /setup 으로 유도되므로,
    // 공개 서버에 최초 기동한 순간 초기 비밀번호를 무제한 추측할 수 있었다. 통과하면
    // admin 비밀번호 교체 + 자동 로그인이라 사이트를 통째로 넘겨주는 경로다.
    let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    let throttle_key = format!("setup|{ip}");
    if state.login_throttle.is_locked(&throttle_key).await {
        let mut ctx = setup_ctx(&state, &session).await?;
        return fail("setup.err.throttled", &mut ctx);
    }

    // 1) 초기 비밀번호 인증 — 콘솔 출력값을 아는 운영자만 통과 (선점 탈취 방지)
    if !crate::pwhash::verify(&form.initial_password, &admin.password_hash).await {
        state.login_throttle.note_failure(&throttle_key).await;
        let mut ctx = setup_ctx(&state, &session).await?;
        return fail("setup.err.initial", &mut ctx);
    }
    state.login_throttle.reset(&throttle_key).await;

    // 2) 도메인 규칙 검증 (순수, domain/setup.rs)
    let valid = match crate::domain::setup::validate(
        &form.site_name,
        &form.initial_password,
        &form.new_password,
        &form.new_password2,
    ) {
        Ok(v) => v,
        Err(e) => {
            let mut ctx = setup_ctx(&state, &session).await?;
            return fail(e.i18n_key(), &mut ctx);
        }
    };

    // 3) 적용: admin 비밀번호 교체 → 사이트명/소개 저장 → 마법사 종료 → 자동 로그인
    let new_hash = crate::pwhash::hash(&form.new_password).await?;
    let mut active: users::ActiveModel = admin.clone().into();
    active.password_hash = Set(new_hash);
    active.password_set_at = Set(Some(chrono::Utc::now().fixed_offset()));
    active.update(&state.db).await?;

    for (key, value) in [
        ("site_name", valid.site_name.as_str()),
        ("site_description", form.site_description.trim()),
        ("setup_pending", "0"),
    ] {
        sqlx::query(
            "INSERT INTO site_settings (key, value) VALUES ($1, $2)
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
        )
        .bind(key)
        .bind(value)
        .execute(&state.pool)
        .await?;
    }
    state.setup_pending.store(false, Ordering::Relaxed);
    tracing::info!("설치 마법사 완료 — 사이트명 '{}', admin 비밀번호 교체됨 (D-124)", valid.site_name);

    super::user::complete_login(&state, &session, admin.id).await?;
    Ok(Redirect::to("/admin").into_response())
}

/// 설치 마법사 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/setup", axum::routing::get(setup_form).post(setup_submit))
}
