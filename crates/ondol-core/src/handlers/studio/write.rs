//! 집필 제어 — `/studio/{id}/write/*`, `/studio/{id}/review/start`.
//!
//! 절 하나가 아니라 **프로젝트 전체(또는 한 장)의 진행**을 다룬다. 잡을 적재하기만 하고
//! 실제 집필은 워커(`book::worker`)가 한다 — 요청 스레드는 LLM 을 기다리지 않는다.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;

use super::*;
use crate::error::Result;
use crate::AppState;

#[derive(Deserialize)]
pub struct WriteStartForm {
    /// 지정 시 그 장의 절만 집필/퇴고(장 단위). 비우면 전체.
    #[serde(default)]
    pub chapter: Option<i64>,
    /// 퇴고 시 작가의 추가 지시(방향성). 집필에선 무시. 비우면 기본 4관점만.
    #[serde(default)]
    pub directive: Option<String>,
}

/// fetch 제출(`X-Requested-With: fetch`)이면 JSON만 반환 → 프런트가 페이지 이동 없이
/// 토스트로 알리고 그 자리에서 진행(WebSocket)을 본다(스크롤 상단 점프 방지).
pub(super) fn is_fetch(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("fetch"))
        .unwrap_or(false)
}

/// 적재 건수를 fetch 면 JSON 으로, 아니면 목차 배너로 돌려준다.
fn started_response(headers: &axum::http::HeaderMap, project_id: i64, started: i64) -> Response {
    if is_fetch(headers) {
        axum::Json(serde_json::json!({ "started": started })).into_response()
    } else {
        // JS 미사용 폴백.
        Redirect::to(&format!("/studio/{project_id}/outline?started={started}")).into_response()
    }
}

/// POST /studio/{id}/write/start — 미작성/stale 섹션을 잡큐에 적재(워커가 처리).
/// `chapter`가 있으면 그 장만, 없으면 전체. 일시정지 상태였으면 재개도 겸한다.
pub async fn write_start(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject,
    headers: axum::http::HeaderMap,
    Form(form): Form<WriteStartForm>,
) -> Result<Response> {
    let started = crate::book::enqueue_sections(&state.pool, project.id, form.chapter).await? as i64;
    Ok(started_response(&headers, project.id, started))
}

/// POST /studio/{id}/review/start — 완료된 절을 AI 퇴고 잡으로 적재(워커가 처리).
/// `chapter`가 있으면 그 장만. write_start와 같은 fetch/리다이렉트 패턴.
pub async fn review_start(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject,
    headers: axum::http::HeaderMap,
    Form(form): Form<WriteStartForm>,
) -> Result<Response> {
    let directive = form.directive.as_deref().unwrap_or("");
    let started =
        crate::book::enqueue_reviews(&state.pool, project.id, form.chapter, directive, "human")
            .await? as i64;
    Ok(started_response(&headers, project.id, started))
}

/// POST /studio/{id}/write/pause|resume|stop —
/// pause/resume: paused 토글. stop: 대기 잡을 비우고 집필 중단(작성된 본문은 보존).
pub async fn write_pause(
    State(state): State<AppState>,
    Path((id, action)): Path<(i64, String)>,
    StudioProject { .. }: StudioProject,
) -> Result<Redirect> {
    match action.as_str() {
        "stop" => {
            // 종료 = 완전 정지: 대기·진행 잡을 모두 취소하고, 진행 중이던 절 상태를
            // 안정 상태로 되돌린다(생성 중→대기, 퇴고 중→초안 — 워커 기동 시 고아 회수와
            // 동일). 이렇게 해야 '진행 중' 잔여가 남지 않아 이후 목차/프로젝트 삭제가 가능.
            // 이미 작성된 본문은 보존한다.
            let mut tx = state.pool.begin().await?;
            sqlx::query(
                "DELETE FROM book_jobs WHERE project_id=$1 AND status IN ('pending','running')",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE book_nodes SET status='pending' WHERE project_id=$1 AND status='generating'",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE book_nodes SET status='drafted' WHERE project_id=$1 AND status='reviewing'",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        "pause" => {
            set_paused(&state, id, true).await?;
        }
        _ => {
            // resume
            set_paused(&state, id, false).await?;
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}")))
}

async fn set_paused(state: &AppState, project_id: i64, paused: bool) -> Result<()> {
    sqlx::query("UPDATE book_projects SET paused=$2 WHERE id=$1")
        .bind(project_id)
        .bind(paused)
        .execute(&state.pool)
        .await?;
    Ok(())
}
