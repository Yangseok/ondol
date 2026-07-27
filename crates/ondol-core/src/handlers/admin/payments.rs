//! 관리자 — 결제(PG) 설정 (D-117, 사용자 요구: "관리자에서 PG 변경 + 확장 가능").
//!
//! 화면은 [`crate::payments::registry`] 메타데이터(`key_fields`)로 **자동 생성**된다 —
//! 새 게이트웨이를 코어에 추가하면 이 화면에 활성 토글·키 입력란이 그대로 나타난다.
//! 저장: 활성 CSV(`pay_enabled`) + 공개 키(`pay_<gw>_<field>`) 평문,
//! 비밀 키(`pay_<gw>_<field>_enc`)는 APP_SECRET 로 암호화(D-071 AI 키와 동일 정책).

use std::collections::HashMap;

use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use tower_sessions::Session;

use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render, setting_value};
use crate::payments;
use crate::AppState;

async fn upsert(state: &AppState, key: &str, value: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO site_settings (key, value) VALUES ($1, $2)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
    )
    .bind(key)
    .bind(value)
    .execute(&state.pool)
    .await?;
    Ok(())
}

/// GET /admin/payments — 게이트웨이 활성/키 설정 화면
pub async fn payments_form(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Shop>,
) -> Result<Response> {
    let enabled = payments::enabled_ids(&state).await?;
    let mut rows = Vec::new();
    for gw in state.payment_gateways.iter().map(|b| &**b) {
        if gw.id() == "mock" {
            continue; // 테스트 전용 — 관리자 화면 비노출
        }
        let mut fields = Vec::new();
        for f in gw.key_fields() {
            let (value, is_set) = if f.secret {
                let enc =
                    setting_value(&state, &format!("pay_{}_{}_enc", gw.id(), f.name), "").await?;
                (String::new(), !enc.is_empty())
            } else {
                let v = setting_value(&state, &format!("pay_{}_{}", gw.id(), f.name), "").await?;
                (v.clone(), !v.is_empty())
            };
            fields.push(serde_json::json!({
                "name": f.name, "label": f.label, "secret": f.secret,
                "value": value, "is_set": is_set,
            }));
        }
        let keys = payments::gateway_keys(&state, gw).await?;
        rows.push(serde_json::json!({
            "id": gw.id(),
            "label": gw.label(),
            "enabled": enabled.iter().any(|id| id == gw.id()),
            "ready": gw.ready(&keys),
            "fields": fields,
        }));
    }
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("gateways", &rows);
    ctx.insert("crypto_ready", &!state.config.app_secret.trim().is_empty());
    Ok(render(&state, "admin/payments.html", &ctx)?.into_response())
}

/// POST /admin/payments — 저장.
/// 폼 키: `enabled_<gw>`(체크박스), `key_<gw>_<field>`(비밀 필드는 빈 값이면 기존 유지 — D-071).
pub async fn payments_update(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    axum::Form(form): axum::Form<HashMap<String, String>>,
) -> Result<Redirect> {
    let mut enabled = Vec::new();
    for gw in state.payment_gateways.iter().map(|b| &**b) {
        if gw.id() == "mock" {
            continue;
        }
        if form.contains_key(&format!("enabled_{}", gw.id())) {
            enabled.push(gw.id().to_string());
        }
        for f in gw.key_fields() {
            let input = form
                .get(&format!("key_{}_{}", gw.id(), f.name))
                .map(|s| s.trim())
                .unwrap_or("");
            if f.secret {
                if input.is_empty() {
                    continue; // 빈 입력 = 기존 비밀 키 유지
                }
                let enc = crate::crypto::encrypt(&state.config.app_secret, input)?;
                upsert(&state, &format!("pay_{}_{}_enc", gw.id(), f.name), &enc).await?;
            } else {
                upsert(&state, &format!("pay_{}_{}", gw.id(), f.name), input).await?;
            }
        }
    }
    upsert(&state, "pay_enabled", &enabled.join(",")).await?;
    Ok(Redirect::to("/admin/payments?saved=1"))
}
