use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, EntityTrait,
};
use serde::Deserialize;
use tower_sessions::Session;

use crate::auth::{current_user, CurrentUser};
use crate::entities::site_settings;
use crate::error::Result;
use crate::AppState;

// 테마는 전부 패키지(themes/<id>/) — 내장 색상 테마(default/dark/forest)도 패키지로 이관됨 (D-066).
// 활성/검증/목록은 installed_themes()를 단일 기준으로 쓴다.

/// 특정 관리 권한 보유자만 통과 (D-048). 슈퍼관리자/is_admin은 모든 권한.
pub async fn require_cap(
    state: &AppState,
    session: &Session,
    cap: crate::domain::access::Capability,
) -> Result<Option<CurrentUser>> {
    let user = current_user(&state.db, session).await?;
    match user {
        Some(u) if u.has(cap) => Ok(Some(u)),
        _ => Ok(None),
    }
}

/// 관리 권한을 하나라도 가진 스태프만 통과 (대시보드 등 공통 진입).
pub(super) async fn require_staff(state: &AppState, session: &Session) -> Result<Option<CurrentUser>> {
    let user = current_user(&state.db, session).await?;
    match user {
        Some(u) if u.access().is_staff() => Ok(Some(u)),
        _ => Ok(None),
    }
}

/// 설치된 스킨 패키지 목록 (D-066): `skins_dir` 하위에서 `templates/board.html`을 가진 디렉터리.
/// 반환 `(id, 표시이름)` — `skin.toml`의 `name = "..."` 있으면 사용, 없으면 id.
pub fn installed_skins(state: &AppState) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&state.config.skins_dir) else {
        return out;
    };
    for e in entries.flatten() {
        let dir = e.path();
        if !dir.join("templates").join("board.html").is_file() {
            continue;
        }
        let id = e.file_name().to_string_lossy().to_string();
        let name = std::fs::read_to_string(dir.join("skin.toml"))
            .ok()
            .and_then(|t| {
                t.lines()
                    .map(str::trim)
                    .find(|l| l.starts_with("name") && l.contains('='))
                    .and_then(|l| l.split('=').nth(1))
                    .map(|v| v.trim().trim_matches('"').to_string())
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.clone());
        out.push((id, name));
    }
    out.sort();
    out
}

/// 설치된 테마 패키지 목록 (D-066): `themes_dir` 하위에서 `theme.toml`을 가진 디렉터리.
/// 반환 `(id, 표시이름)` — `theme.toml`의 `name = "..."` 있으면 사용, 없으면 id.
pub fn installed_themes(state: &AppState) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&state.config.themes_dir) else {
        return out;
    };
    for e in entries.flatten() {
        let dir = e.path();
        if !dir.join("theme.toml").is_file() {
            continue;
        }
        let id = e.file_name().to_string_lossy().to_string();
        let name = std::fs::read_to_string(dir.join("theme.toml"))
            .ok()
            .and_then(|t| {
                t.lines()
                    .map(str::trim)
                    .find(|l| l.starts_with("name") && l.contains('='))
                    .and_then(|l| l.split('=').nth(1))
                    .map(|v| v.trim().trim_matches('"').to_string())
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.clone());
        out.push((id, name));
    }
    out.sort();
    out
}

/// 체크박스 일괄 삭제 공용 폼 (ids 다중값)
#[derive(Deserialize)]
pub struct IdsForm {
    #[serde(default)]
    pub ids: Vec<i64>,
}

/// 관리자 목록의 체크박스 일괄 삭제 핸들러를 생성한다.
/// 권한 확인 → 선택 id를 `delete_many` → 목록으로 복귀하는 동일 골격을 한 줄로 선언한다.
/// (파일/추가 정리가 필요한 boards·posts·shop_products는 전용 핸들러를 유지한다.)
macro_rules! bulk_delete_handler {
    ($name:ident, $entity:ty, $col:ty, $cap:expr, $redirect:literal) => {
        pub async fn $name(
            State(state): State<AppState>,
            session: Session,
            axum_extra::extract::Form(form): axum_extra::extract::Form<$crate::handlers::admin::IdsForm>,
        ) -> $crate::error::Result<Redirect> {
            if $crate::handlers::admin::require_cap(&state, &session, $cap)
                .await?
                .is_none()
            {
                return Ok(Redirect::to("/"));
            }
            if !form.ids.is_empty() {
                <$entity>::delete_many()
                    .filter(<$col>::Id.is_in(form.ids))
                    .exec(&state.db)
                    .await?;
            }
            Ok(Redirect::to($redirect))
        }
    };
}

/// site_settings 단일 키 upsert (관리 화면 공용)
pub(super) async fn upsert_setting(state: &AppState, key: &str, value: &str) -> Result<()> {
    match site_settings::Entity::find_by_id(key.to_string()).one(&state.db).await? {
        Some(row) => {
            let mut am: site_settings::ActiveModel = row.into();
            am.value = Set(value.to_string());
            am.update(&state.db).await?;
        }
        None => {
            site_settings::ActiveModel {
                key: Set(key.to_string()),
                value: Set(value.to_string()),
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(())
}


mod overview;
mod structure;
mod members;
mod content;
mod settings;
mod shop;
pub use overview::*;
pub use structure::*;
pub use members::*;
pub use content::*;
pub use settings::*;
pub use shop::*;

