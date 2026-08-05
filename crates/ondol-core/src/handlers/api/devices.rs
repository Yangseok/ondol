//! 내 기기 관리 (§12-2, D-172) — `GET`/`PATCH`/`DELETE /api/v1/auth/devices`.
//!
//! 등록은 별도 경로가 아니라 **로그인 요청에 실어 보낸다**([`register_device`], `app_auth.rs`가
//! 부른다) — 기기 하나를 등록하려고 별도 왕복을 만들 이유가 없다. 여기 세 엔드포인트는
//! 이미 등록된 기기를 **보고 관리**하는 것만 한다.
//!
//! 폐기(`DELETE`)는 기기 행에 `revoked_at`을 찍는 것으로 끝나지 않는다 — **같은 트랜잭션**에서
//! 그 기기가 물고 있는 `api_tokens`도 폐기해야 "원격 로그아웃"이 실제로 로그아웃이 된다(D-157:
//! 되돌릴 수 없다고 말해 놓고 안 되돌리면 그 화면은 거짓말이다).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Extension;
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::domain::device::{devices_to_evict, should_touch_last_seen, validate_registration, DeviceSlot};
use crate::AppState;
use super::app_auth::require_user;
use super::*;

/// 로그인 요청에 실려 오는 기기 정보 — 없으면(웹 등) 기기 등록 자체를 건너뛴다.
#[derive(Debug, Deserialize, Default, Clone)]
pub struct DeviceInfo {
    pub device_id: String,
    pub platform: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub os_version: String,
    #[serde(default)]
    pub app_version: String,
}

/// 로그인 시 기기를 등록/갱신한다 — `app_auth.rs`의 세 로그인 경로(비밀번호·Apple·복구)가
/// 공유한다. 형식이 잘못된 `device_id`/`platform`은 **로그인 자체를 막지 않고** 조용히
/// 기기 등록만 건너뛴다(`None`) — 기기 관리는 부가 기능이지 로그인의 전제조건이 아니다.
///
/// 반환값: 검증을 통과했으면 `Some((정규화된 device_id, 처음 보는 기기인가))` — 호출부가
/// 그 device_id 를 발급 토큰에 그대로 찍고, "처음 보는 기기"면 알림을 큐잉한다.
pub async fn register_device(
    state: &AppState,
    user_id: i64,
    info: &DeviceInfo,
    ip: &str,
) -> anyhow::Result<Option<(String, bool)>> {
    let Ok(reg) = validate_registration(&info.device_id, &info.platform, &info.model, &info.os_version, &info.app_version) else {
        return Ok(None);
    };

    let existing: Option<(Option<chrono::DateTime<chrono::Utc>>,)> = sqlx::query_as(
        "SELECT last_seen_at FROM user_devices WHERE user_id = $1 AND device_id = $2",
    )
    .bind(user_id)
    .bind(&reg.device_id)
    .fetch_optional(&state.pool)
    .await?;

    match existing {
        None => {
            // 새 기기 — 상한(20대)을 넘기면 가장 오래 미사용한 기기부터 밀어낸다. 그 기기의
            // 토큰도 같은 트랜잭션에서 폐기한다(안 하면 목록에서는 사라졌는데 세션은 산다).
            let slots: Vec<(String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
                "SELECT device_id, last_seen_at FROM user_devices WHERE user_id = $1 AND revoked_at IS NULL",
            )
            .bind(user_id)
            .fetch_all(&state.pool)
            .await?;
            let slots: Vec<DeviceSlot> = slots
                .into_iter()
                .map(|(device_id, last_seen_at)| DeviceSlot { device_id, last_seen_at: last_seen_at.timestamp() })
                .collect();
            let evict = devices_to_evict(&slots, &reg.device_id);

            let mut tx = state.pool.begin().await?;
            if !evict.is_empty() {
                sqlx::query("UPDATE user_devices SET revoked_at = now() WHERE user_id = $1 AND device_id = ANY($2)")
                    .bind(user_id)
                    .bind(&evict)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("UPDATE api_tokens SET revoked = true WHERE user_id = $1 AND device_id = ANY($2)")
                    .bind(user_id)
                    .bind(&evict)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query(
                "INSERT INTO user_devices(user_id, device_id, platform, model, os_version, app_version, last_ip)
                 VALUES($1,$2,$3,$4,$5,$6,$7)",
            )
            .bind(user_id)
            .bind(&reg.device_id)
            .bind(reg.platform.as_str())
            .bind(&reg.model)
            .bind(&reg.os_version)
            .bind(&reg.app_version)
            .bind(ip)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(Some((reg.device_id, true)))
        }
        Some((last_seen_at,)) => {
            // 다시 보는 기기 — **로그인은 항상 갱신한다**(드문 이벤트라 스로틀 대상이 아니다,
            // 스로틀은 아래 `touch_device_on_refresh`처럼 반복되는 갱신에만 건다).
            // `revoked_at`도 여기서 지운다: 원격 로그아웃된 기기라도 비밀번호로 다시 로그인했다면
            // 그건 새로 신뢰하겠다는 명시적 행동이다.
            let _ = last_seen_at; // 로그인 경로는 스로틀을 안 보므로 값 자체는 안 쓴다.
            sqlx::query(
                "UPDATE user_devices
                    SET platform = $3, model = $4, os_version = $5, app_version = $6,
                        last_ip = $7, last_seen_at = now(), revoked_at = NULL
                  WHERE user_id = $1 AND device_id = $2",
            )
            .bind(user_id)
            .bind(&reg.device_id)
            .bind(reg.platform.as_str())
            .bind(&reg.model)
            .bind(&reg.os_version)
            .bind(&reg.app_version)
            .bind(ip)
            .execute(&state.pool)
            .await?;
            Ok(Some((reg.device_id, false)))
        }
    }
}

/// 토큰 갱신 시 이 기기의 `last_seen_at`을 건드릴지 — 갱신은 로그인보다 훨씬 잦으므로
/// 15분 스로틀(`should_touch_last_seen`)을 적용한다. 새 기기 정보를 다시 받지 않는다 —
/// refresh 요청 자체에 기기 필드가 없다(등록은 로그인에서만 일어난다).
pub async fn touch_device_on_refresh(state: &AppState, user_id: i64, device_id: &str) -> anyhow::Result<()> {
    let last_seen: Option<(chrono::DateTime<chrono::Utc>,)> = sqlx::query_as(
        "SELECT last_seen_at FROM user_devices WHERE user_id = $1 AND device_id = $2",
    )
    .bind(user_id)
    .bind(device_id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((last_seen_at,)) = last_seen else { return Ok(()) };
    if !should_touch_last_seen(last_seen_at.timestamp(), chrono::Utc::now().timestamp()) {
        return Ok(());
    }
    sqlx::query("UPDATE user_devices SET last_seen_at = now() WHERE user_id = $1 AND device_id = $2")
        .bind(user_id)
        .bind(device_id)
        .execute(&state.pool)
        .await?;
    Ok(())
}

fn device_json(
    row: &(String, String, String, String, String, String, chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>),
    current_device_id: Option<&str>,
) -> serde_json::Value {
    let (device_id, platform, model, os_version, app_version, label, first_seen_at, last_seen_at) = row;
    json!({
        "device_id": device_id,
        "platform": platform,
        "model": model,
        "os_version": os_version,
        "app_version": app_version,
        "label": label,
        "first_seen_at": first_seen_at.to_rfc3339(),
        "last_seen_at": last_seen_at.to_rfc3339(),
        "current": current_device_id == Some(device_id.as_str()),
    })
}

/// GET /api/v1/auth/devices — 내 기기 목록(최근 사용순), 지금 요청에 쓴 기기를 표시한다.
pub async fn list_devices(State(state): State<AppState>, Extension(auth): Extension<ApiAuth>) -> ApiResult {
    let user_id = require_user(&auth)?;
    #[allow(clippy::type_complexity)]
    let rows: Vec<(String, String, String, String, String, String, chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> =
        sqlx::query_as(
            "SELECT device_id, platform, model, os_version, app_version, label, first_seen_at, last_seen_at
               FROM user_devices
              WHERE user_id = $1 AND revoked_at IS NULL
              ORDER BY last_seen_at DESC",
        )
        .bind(user_id)
        .fetch_all(&state.pool)
        .await
        .map_err(db_500)?;
    let data: Vec<_> = rows.iter().map(|r| device_json(r, auth.device_id.as_deref())).collect();
    Ok(Json(json!({ "data": data })).into_response())
}

#[derive(Deserialize)]
pub struct RenameDeviceBody {
    pub label: String,
}

/// PATCH /api/v1/auth/devices/{device_id} — 이름(label)만 바꾼다.
pub async fn rename_device(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(device_id): Path<String>,
    Json(body): Json<RenameDeviceBody>,
) -> ApiResult {
    let user_id = require_user(&auth)?;
    let label: String = body.label.trim().chars().take(100).collect();
    let n = sqlx::query(
        "UPDATE user_devices SET label = $3 WHERE user_id = $1 AND device_id = $2 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .bind(&device_id)
    .bind(&label)
    .execute(&state.pool)
    .await
    .map_err(db_500)?
    .rows_affected();
    if n == 0 {
        return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Device not found."));
    }
    Ok(Json(json!({ "data": { "device_id": device_id, "label": label } })).into_response())
}

/// DELETE /api/v1/auth/devices/{device_id} — 원격 로그아웃. **토큰까지 폐기한다** —
/// 아니면 목록에서는 사라졌는데 그 기기는 계속 로그인 상태인 거짓 화면이 된다(D-157).
/// 지금 이 요청에 쓴 기기를 지우면 이 요청 이후 그 기기는 바로 로그아웃된다.
pub async fn revoke_device(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(device_id): Path<String>,
) -> ApiResult {
    let user_id = require_user(&auth)?;
    let mut tx = state.pool.begin().await.map_err(db_500)?;
    let n = sqlx::query(
        "UPDATE user_devices SET revoked_at = now()
          WHERE user_id = $1 AND device_id = $2 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .bind(&device_id)
    .execute(&mut *tx)
    .await
    .map_err(db_500)?
    .rows_affected();
    if n == 0 {
        return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Device not found."));
    }
    sqlx::query("UPDATE api_tokens SET revoked = true WHERE user_id = $1 AND device_id = $2")
        .bind(user_id)
        .bind(&device_id)
        .execute(&mut *tx)
        .await
        .map_err(db_500)?;
    tx.commit().await.map_err(db_500)?;
    Ok(Json(json!({ "data": { "revoked": true } })).into_response())
}
