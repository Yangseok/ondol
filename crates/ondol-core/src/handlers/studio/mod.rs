//! AI 장편 저작 스튜디오 (D-070) — 독립 저작 서비스.
//!
//! 게시판과 결합하지 않는다(`book_*` 도메인). 접근은 `Capability::Studio`(관리자 자동 보유 +
//! RBAC '작가 그룹' 부여). 이 모듈은 프로젝트/기획을 담당하고, 목차·집필·발행은 후속 모듈에서.

use std::collections::HashMap;

use axum::extract::{FromRequestParts, Path};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Redirect, Response};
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

/// 파생 사이트도 읽는다 (D-329) — 칸을 더해도 사이트가 깨지지 않게 `non_exhaustive` 로 둔다.
#[derive(Serialize, sqlx::FromRow)]
#[non_exhaustive]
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

/// **이 모듈 밖으로 내보내지 않는다** (D-231) — 판정을 직접 부를 수 있으면
/// 부르는 것을 잊을 수도 있다. 밖에서 쓸 수 있는 것은 `StudioProject` 와 `guard_project` 뿐이다.
fn can_access(created_by: Option<i64>, u: &CurrentUser) -> bool {
    u.is_admin || (created_by.is_some() && created_by == Some(u.id))
}

async fn load_project(state: &AppState, id: i64) -> Result<Option<ProjectFull>> {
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

/// 권한 + 프로젝트를 한 번에 — `gate` → `load_project` → `can_access` 세 단계의 단일 경로.
///
/// 반환이 `None` 인 세 이유(권한 없음·프로젝트 없음·남의 것)를 **구분하지 않는다**:
/// 구분해 답하면 남의 프로젝트 id가 존재하는지가 새어 나간다.
pub(super) async fn guard_project(
    state: &AppState,
    session: &Session,
    id: i64,
) -> Result<Option<(CurrentUser, ProjectFull)>> {
    let Some(user) = gate(state, session).await? else {
        return Ok(None);
    };
    project_for(state, id, user).await
}

/// 권한을 **이미 확인한** 사용자에게 프로젝트를 준다 — 소유 판정까지.
///
/// `gate` 를 다시 부르지 않는 갈래가 따로 있는 이유: 추출기는 "권한 없음"과 "내 것이 아님"의
/// 행선지가 달라 `gate` 를 직접 불러야 하는데, 그러고 나서 `guard_project` 를 부르면
/// 요청마다 세션→회원 조회가 두 번 돈다.
async fn project_for(
    state: &AppState,
    id: i64,
    user: CurrentUser,
) -> Result<Option<(CurrentUser, ProjectFull)>> {
    let Some(project) = load_project(state, id).await? else {
        return Ok(None);
    };
    Ok(can_access(project.created_by, &user).then_some((user, project)))
}

/// 프로젝트 접근 가드 **추출기** (D-231) — 스튜디오의 인가를 핸들러 시그니처로 끌어올린다.
///
/// D-080이 관리자 화면에 `RequireCap`/`Staff`로 한 것을 스튜디오에 한 것이다. 예전에는
/// 핸들러 본문마다 `gate → load_project → can_access` 세 줄을 반복했고(47곳),
/// **빠뜨려도 컴파일이 통과했다** — 인가 누락이 실행해 봐야만 드러났다. 이제 `project`를
/// 얻는 길이 이 추출기뿐이라 누락은 타입 오류가 된다 (AOP, D-034).
///
/// 실패는 한 가지 모양이다: 권한이 없으면 홈, 그 밖엔 `/studio`. 예전에는 같은 인가 실패가
/// 리다이렉트 2종·JSON 2종·403 텍스트로 갈라져 있었다.
///
/// 경로의 `{id}`를 읽는다 — 스튜디오의 프로젝트 스코프 라우트는 전부 이 이름을 쓴다.
/// 핸들러가 `Path<(i64, i64)>` 등으로 다시 꺼내 쓰는 것과 공존한다(경로 파라미터는
/// 소비되지 않는다).
#[non_exhaustive]
pub struct StudioProject {
    pub user: CurrentUser,
    pub project: ProjectFull,
}

impl FromRequestParts<AppState> for StudioProject {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> std::result::Result<Self, Self::Rejection> {
        let session = Session::from_request_parts(parts, state)
            .await
            .map_err(|e| e.into_response())?;
        // 권한 부족과 "그런 프로젝트 없음"의 행선지를 나누는 것은 의도적이다 —
        // 스튜디오 자체가 막힌 사람을 `/studio`로 보내면 거기서 다시 튕겨 두 번 돈다.
        let Some(user) = gate(state, &session).await.map_err(|e| e.into_response())? else {
            return Err(Redirect::to("/").into_response());
        };
        let to_studio = || Redirect::to("/studio").into_response();
        let id = Path::<HashMap<String, String>>::from_request_parts(parts, state)
            .await
            .ok()
            .and_then(|Path(p)| p.get("id")?.parse::<i64>().ok())
            .ok_or_else(to_studio)?;
        match project_for(state, id, user).await.map_err(|e| e.into_response())? {
            Some((user, project)) => Ok(StudioProject { user, project }),
            None => Err(to_studio()),
        }
    }
}

/// POST /studio/{id}/outline/generate — 기획으로 목차 트리를 AI 생성(기존 목차 교체).
/// 장수·장당 절수·절당 글자수를 지정할 수 있고, 비우면 분량 기준 자동.
/// 저작 스튜디오 역할(role: planner|writer|summarizer) 배정 프리셋 — 동기 핸들러의 graceful용.
/// 세부 역할(`studio_{role}`) 우선, 없으면 기본 `studio`. 빈 모델/미배정이면 None. D-072.
pub(super) async fn studio_preset_opt(state: &AppState, role: &str) -> Option<crate::ai::Preset> {
    studio_preset_for(state, role).await.map(|(_, preset)| preset)
}

/// [`studio_preset_opt`] 와 같되, 어느 배정에서 골랐는지(purpose)도 준다 — 단가를 같은 배정에서 찾는다 (D-327).
pub(super) async fn studio_preset_for(state: &AppState, role: &str) -> Option<(String, crate::ai::Preset)> {
    let secret = &state.config.app_secret;
    for purpose in [format!("studio_{role}"), "studio".to_string()] {
        if let Ok(Some(p)) = crate::ai::resolve_preset(&state.pool, secret, &purpose).await {
            if !p.model.trim().is_empty() {
                return Some((purpose, p));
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
///
/// 판정 SQL 은 `infrastructure::studio_repository` 한 곳에 있다 (D-263) — 화면 일곱 곳이
/// 부르는 규칙이라 각자 조회하면 하나만 고쳐지는 일이 생긴다.
pub(super) async fn project_busy(state: &AppState, project_id: i64) -> Result<bool> {
    Ok(state.sections().project_busy(project_id).await?)
}

mod projects;
mod outline;
mod bible;
mod publish;
mod nodes;
/// 목차 **구조** 편집(추가·삭제·이동) — 절의 내용이 아니라 자리를 바꾼다 (D-263 분해).
mod outline_edit;
/// 집필 제어(시작·퇴고·일시정지·종료) — 절 하나가 아니라 프로젝트 진행을 다룬다 (D-263 분해).
mod write;
mod critique;
mod media;
mod proposals;
/// 일관성 점검 리포트의 이력과 실행 전 예상 (D-327).
mod report;
/// 작품 바이블의 관계·사건·복선 탭 — 회차에 따라 달라지는 설정 (D-326).
mod storyline;
/// 원고 가져오기와 파일 내보내기 (D-328).
mod transfer;
pub use projects::*;
pub use outline::*;
pub use bible::*;
pub use publish::*;
pub use nodes::*;
pub use outline_edit::*;
pub use write::*;
pub use critique::*;
pub use media::*;
pub use proposals::*;
pub use report::*;
pub use storyline::{event_add, event_move, event_update, relation_add, relation_update, thread_due};
pub use transfer::{export_docx, export_epub, export_txt, import_apply, import_page, import_preview};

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
        .route("/studio/{id}/report/{rid}", get(report_view))
        .route("/studio/{id}/report/{rid}/delete", post(report_delete))
        .route("/studio/{id}/estimate", get(estimate))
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
        .route("/studio/{id}/bible/relation/add", post(relation_add))
        .route("/studio/{id}/bible/relation/{item}", post(relation_update))
        .route("/studio/{id}/bible/event/add", post(event_add))
        .route("/studio/{id}/bible/event/{item}", post(event_update))
        .route("/studio/{id}/bible/event/{item}/move", post(event_move))
        .route("/studio/{id}/bible/{kind}/{item}/delete", post(bible_delete))
        .route("/studio/{id}/bible/{kind}/{item}/visibility", post(bible_visibility))
        .route("/studio/{id}/suggest", post(bible_suggest))
        .route("/studio/{id}/threads", get(threads_page))
        .route("/studio/{id}/threads/add", post(thread_add))
        .route("/studio/{id}/threads/{tid}/resolve", post(thread_resolve))
        .route("/studio/{id}/threads/{tid}/reopen", post(thread_reopen))
        .route("/studio/{id}/threads/{tid}/delete", post(thread_delete))
        .route("/studio/{id}/threads/{tid}/due", post(thread_due))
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
        .route("/studio/{id}/node/{nid}/draft", post(node_draft))
        .route("/studio/{id}/node/{nid}/draft/discard", post(node_draft_discard))
        .route("/studio/{id}/node/{nid}/assist", post(node_assist))
        .route("/studio/{id}/node/{nid}/extract", post(proposals_extract))
        .route("/studio/{id}/node/{nid}/proposals", get(node_proposals))
        .route("/studio/{id}/proposals", get(proposals_page))
        .route("/studio/{id}/proposals/{card}/accept", post(proposal_accept))
        .route("/studio/{id}/proposals/{card}/dismiss", post(proposal_dismiss))
        .route("/studio/{id}/node/{nid}/clear", post(node_clear))
        .route("/studio/{id}/node/{nid}/regenerate", post(node_regenerate))
        .route("/studio/{id}/node/{nid}/review", post(node_review))
        .route("/studio/{id}/node/{nid}/approve", post(node_approve))
        .route("/studio/{id}/node/{nid}/revert/{rev}", post(node_revert))
        .route("/studio/{id}/node/{nid}/revision/{rev}", get(node_revision))
        .route("/studio/{id}/node/{nid}/revision/{rev}/diff", get(node_revision_diff))
        // D-071: 모델 설정은 관리자 ▸ AI 모델 관리(/admin/ai)로 통합(스튜디오별 설정 폐지)
        .route("/studio/{id}/publish", get(publish))
        .route("/studio/{id}/publish/board", post(publish_board))
        .route("/studio/{id}/publish/serial", post(publish_serial))
        .route("/studio/{id}/publish/reader", post(publish_reader))
        .route("/studio/{id}/export/pdf", get(export_pdf))
        .route("/studio/{id}/export/markdown", get(export_markdown))
        .route("/studio/{id}/export/print", get(export_print))
        .route("/studio/{id}/export/txt", get(export_txt))
        .route("/studio/{id}/export/epub", get(export_epub))
        .route("/studio/{id}/export/docx", get(export_docx))
        .route("/studio/{id}/import", get(import_page).post(import_apply))
        .route("/studio/{id}/import/preview", post(import_preview));

    // 위키 발행은 위키 기능에 딸린 경로다 (D-163).
    #[cfg(feature = "wiki")]
    let r = r.route("/studio/{id}/publish/wiki", post(publish_wiki));
    r
}
