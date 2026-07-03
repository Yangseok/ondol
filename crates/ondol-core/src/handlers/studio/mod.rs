//! AI 장편 저작 스튜디오 (D-070) — 독립 저작 서비스.
//!
//! 게시판과 결합하지 않는다(`book_*` 도메인). 접근은 `Capability::Studio`(관리자 자동 보유 +
//! RBAC '작가 그룹' 부여). 이 모듈은 프로젝트/기획을 담당하고, 목차·집필·발행은 후속 모듈에서.

use serde::Serialize;
use tower_sessions::Session;

use super::admin::require_cap;
use crate::auth::CurrentUser;
use crate::domain::access::Capability;
use crate::error::Result;
use crate::AppState;

/// 스튜디오 진입 게이트 — 권한 없으면 None(호출부에서 홈 리다이렉트).
pub(super) async fn gate(state: &AppState, session: &Session) -> Result<Option<CurrentUser>> {
    require_cap(state, session, Capability::Studio).await
}

/// LLM 응답에서 코드펜스(```json …```)를 벗겨 순수 JSON만 남긴다. (outline·bible 공용)
pub(super) fn extract_json(s: &str) -> &str {
    let t = s.trim();
    let t = t.strip_prefix("```json").or_else(|| t.strip_prefix("```")).unwrap_or(t);
    t.trim().trim_end_matches("```").trim()
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ProjectFull {
    pub id: i64,
    pub title: String,
    pub kind: String,
    pub genre: String,
    pub seed: String,
    pub logline: String,
    pub synopsis: String,
    pub tone: String,
    pub audience: String,
    pub pov: String,
    pub target_chars: i64,
    pub status: String,
    pub paused: bool,
    pub created_by: Option<i64>,
}

pub(super) fn can_access(created_by: Option<i64>, u: &CurrentUser) -> bool {
    u.is_admin || (created_by.is_some() && created_by == Some(u.id))
}

pub(super) async fn load_project(state: &AppState, id: i64) -> Result<Option<ProjectFull>> {
    Ok(sqlx::query_as::<_, ProjectFull>(
        "SELECT id, title, kind, genre, seed, logline, synopsis, tone, audience, pov,
                target_chars, status, paused, created_by
         FROM book_projects WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?)
}

/// POST /studio/{id}/outline/generate — 기획으로 목차 트리를 AI 생성(기존 목차 교체).
/// 장수·장당 절수·절당 글자수를 지정할 수 있고, 비우면 분량 기준 자동.
/// 저작 스튜디오 역할(role: planner|writer|summarizer) 배정 프리셋 — 동기 핸들러의 graceful용.
/// 세부 역할(`studio_{role}`) 우선, 없으면 기본 `studio`. 빈 모델/미배정이면 None. D-072.
pub(super) async fn studio_preset_opt(state: &AppState, role: &str) -> Option<crate::ai::Preset> {
    let secret = &state.config.app_secret;
    for purpose in [format!("studio_{role}"), "studio".to_string()] {
        if let Ok(Some(p)) = crate::ai::resolve_preset(&state.pool, secret, &purpose).await {
            if !p.model.trim().is_empty() {
                return Some(p);
            }
        }
    }
    None
}

/// POST /studio/{id}/outline/clear — 목차(장·절·본문) 전체 삭제. 프로젝트는 유지(planning으로).
/// 집필/퇴고 진행 중인지 — 대기·실행 잡이 있거나 생성·퇴고 중인 절이 있으면 true.
/// 진행 중 삭제(절/목차/프로젝트)를 막아 워커가 사라진 노드를 처리하다 꼬이는 것을 방지.
pub(super) async fn project_busy(state: &AppState, project_id: i64) -> Result<bool> {
    // 일시정지/종료된 프로젝트는 워커가 잡을 집지 않으므로(진행 중 아님) 삭제를 허용한다
    // — 종료 후에도 잔여 상태 때문에 영영 못 지우던 교착을 푼다. paused면 즉시 not-busy.
    let paused: bool = sqlx::query_scalar("SELECT paused FROM book_projects WHERE id=$1")
        .bind(project_id)
        .fetch_optional(&state.pool)
        .await?
        .unwrap_or(false);
    if paused {
        return Ok(false);
    }
    let (n,): (i64,) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND status IN ('pending','running'))
              + (SELECT COUNT(*) FROM book_nodes WHERE project_id=$1 AND status IN ('generating','reviewing'))",
    )
    .bind(project_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(n > 0)
}


mod projects;
mod outline;
mod bible;
mod publish;
mod nodes;
pub use projects::*;
pub use outline::*;
pub use bible::*;
pub use publish::*;
pub use nodes::*;

