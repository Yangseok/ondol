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

/// LLM 응답에서 코드펜스를 벗겨 순수 JSON만 남기기 — bible 등이 쓰던 기존 경로 유지.
/// (본체는 목차 생성 코어와 함께 book 모듈로 이동, D-109)
pub(super) use crate::book::extract_json;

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
    /// 검토 필요 절 발생 시 후속 집필 자동 일시정지 (D-105, 기본 켬).
    pub pause_on_review: bool,
    pub created_by: Option<i64>,
    /// AI 집필 언어 (D-094) — 산출물 언어. UI 언어와 독립. ko|en|ja.
    pub writing_lang: String,
    /// 리더 공개 절 수 (D-149) — None 이면 완성 구간까지 전부 공개.
    pub published_upto: Option<i64>,
}

pub(super) fn can_access(created_by: Option<i64>, u: &CurrentUser) -> bool {
    u.is_admin || (created_by.is_some() && created_by == Some(u.id))
}

pub(super) async fn load_project(state: &AppState, id: i64) -> Result<Option<ProjectFull>> {
    Ok(sqlx::query_as::<_, ProjectFull>(
        "SELECT id, title, kind, genre, seed, logline, synopsis, tone, audience, pov,
                target_chars, status, paused, pause_on_review, created_by, writing_lang,
                published_upto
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

/// 프리셋 writer + **사용자 일일 예산** (D-149).
///
/// 스튜디오는 한 번의 클릭이 LLM 을 여러 번 부르는 화면이 많아, 예산은 호출 단위로 세는
/// 데코레이터에 맡긴다. 소진되면 `generate` 가 [`crate::ai::QuotaExceeded`] 로 실패한다.
pub(super) fn studio_writer(
    state: &AppState,
    preset: &crate::ai::Preset,
    user_id: i64,
) -> std::sync::Arc<dyn crate::ai::AiWriter> {
    crate::ai::metered(
        crate::ai::writer_from_preset(preset, &state.http, state.config.ai_timeout()),
        &state.pool,
        Some(user_id),
        state.config.ai_daily_limit,
    )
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
mod critique;
mod media;
pub use projects::*;
pub use outline::*;
pub use bible::*;
pub use publish::*;
pub use nodes::*;
pub use critique::*;
pub use media::*;


/// AI 장편 저작 스튜디오 라우트 (D-070, Capability::Studio) — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    let r = axum::Router::new()
        .route("/studio", get(home).post(create))
        .route("/studio/new", get(new_form))
        .route("/studio/{id}", get(dashboard))
        .route("/studio/{id}/plan", get(plan).post(plan_save))
        .route("/studio/{id}/plan/draft", post(plan_draft))
        .route("/studio/{id}/writing-lang", post(writing_lang_set))
        .route("/studio/{id}/report", get(report_page))
        .route("/studio/{id}/report/run", post(report_run))
        .route("/studio/{id}/bible", get(bible_page))
        .route("/studio/{id}/bible/canon/add", post(canon_add))
        .route("/studio/{id}/bible/character/add", post(character_add))
        .route("/studio/{id}/bible/lore/add", post(lore_add))
        .route("/studio/{id}/bible/beat/add", post(beat_add))
        .route("/studio/{id}/bible/canon/{item}", post(canon_update))
        .route("/studio/{id}/bible/canon/{item}/approve", post(canon_approve))
        .route("/studio/{id}/bible/character/{item}", post(character_update))
        .route("/studio/{id}/bible/lore/{item}", post(lore_update))
        .route("/studio/{id}/bible/beat/{item}", post(beat_update))
        .route("/studio/{id}/bible/{kind}/{item}/delete", post(bible_delete))
        .route("/studio/{id}/suggest", post(bible_suggest))
        .route("/studio/{id}/threads", get(threads_page))
        .route("/studio/{id}/threads/add", post(thread_add))
        .route("/studio/{id}/threads/{tid}/resolve", post(thread_resolve))
        .route("/studio/{id}/threads/{tid}/reopen", post(thread_reopen))
        .route("/studio/{id}/threads/{tid}/delete", post(thread_delete))
        .route("/studio/{id}/outline", get(outline))
        .route("/studio/{id}/outline/status", get(outline_status))
        .route("/studio/{id}/outline/gen-status", get(outline_gen_status))
        .route("/studio/{id}/outline/ws", get(outline_ws))
        .route("/studio/{id}/outline/generate", post(outline_generate))
        .route("/studio/{id}/outline/add", post(node_add))
        .route("/studio/{id}/outline/clear", post(outline_clear))
        .route("/studio/{id}/delete", post(project_delete))
        .route("/studio/{id}/review-gate", post(review_gate))
        .route("/studio/{id}/media", post(media_upload))
        .route("/studio/{id}/media/{mid}/delete", post(media_delete))
        .route("/studio/{id}/reset", post(project_reset))
        .route("/studio/{id}/outline/node/{nid}", post(node_update))
        .route("/studio/{id}/outline/node/{nid}/delete", post(node_delete))
        .route("/studio/{id}/outline/node/{nid}/move", post(node_move))
        .route("/studio/{id}/write/start", post(write_start))
        .route("/studio/{id}/review/start", post(review_start))
        .route("/studio/{id}/critique", post(critique_run))
        .route("/studio/{id}/critique/{cid}/apply", post(critique_apply))
        .route("/studio/{id}/write/{action}", post(write_pause))
        .route("/studio/{id}/node/{nid}", get(node_view))
        .route("/studio/{id}/node/{nid}/panel", get(node_panel))
        .route("/studio/{id}/node/{nid}/edit", post(node_edit))
        .route("/studio/{id}/node/{nid}/clear", post(node_clear))
        .route("/studio/{id}/node/{nid}/regenerate", post(node_regenerate))
        .route("/studio/{id}/node/{nid}/review", post(node_review))
        .route("/studio/{id}/node/{nid}/approve", post(node_approve))
        .route("/studio/{id}/node/{nid}/revert/{rev}", post(node_revert))
        .route("/studio/{id}/node/{nid}/revision/{rev}", get(node_revision))
        // D-071: 모델 설정은 관리자 ▸ AI 모델 관리(/admin/ai)로 통합(스튜디오별 설정 폐지)
        .route("/studio/{id}/publish", get(publish))
        .route("/studio/{id}/publish/board", post(publish_board))
        .route("/studio/{id}/publish/serial", post(publish_serial))
        .route("/studio/{id}/publish/reader", post(publish_reader))
        .route("/studio/{id}/export/pdf", get(export_pdf))
        .route("/studio/{id}/export/markdown", get(export_markdown))
        .route("/studio/{id}/export/print", get(export_print));

    // 위키 발행은 위키 기능에 딸린 경로다 (D-163).
    #[cfg(feature = "wiki")]
    let r = r.route("/studio/{id}/publish/wiki", post(publish_wiki));
    r
}
