use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::handlers::{page_context, render};
use crate::error::Result;
use crate::AppState;
use super::*;

// ── /studio/{id}/node/{nid} — 섹션 검토·버전·파급 ─────────────────
#[derive(Serialize, sqlx::FromRow)]
struct NodeView {
    id: i64,
    title: String,
    brief: String,
    content: String,
    summary: String,
    status: String,
    char_count: i64,
    target_chars: i64,
    order_index: i64,
    /// needs_review 사유 (D-105) — key␟params 원문. 표시는 humanize를 거친 별도 컨텍스트로.
    review_reason: String,
}
#[derive(Serialize, sqlx::FromRow)]
struct RevRow {
    id: i64,
    source: String,
    reason: String,
    chars: i64,
    created_at: chrono::DateTime<chrono::Utc>,
}

/// 절 수정/재생성 시 그 이후(하류) 완료 섹션을 stale 표시(본문은 보존, 자동 재생성 안 함 §C).
async fn mark_downstream_stale(
    pool: &sqlx::PgPool,
    project_id: i64,
    order_index: i64,
) -> std::result::Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE book_nodes SET status='stale'
         WHERE project_id=$1 AND kind='section' AND order_index > $2 AND status IN ('drafted','approved')",
    )
    .bind(project_id)
    .bind(order_index)
    .execute(pool)
    .await?;
    Ok(())
}

/// 버전 사유를 표시 언어 문장으로(st.rev.* 키 → humanize, 레거시 원문은 그대로. D-093/D-105).
fn humanize_revs(ui: &str, revs: &mut [RevRow]) {
    for r in revs.iter_mut() {
        r.reason = crate::i18n::humanize(ui, &r.reason);
    }
}

/// needs_review 사유(key␟params)를 표시 언어 문장으로. 해당 없으면 None.
fn humanized_reason(ui: &str, status: &str, raw: &str) -> Option<String> {
    (status == "needs_review" && !raw.is_empty()).then(|| crate::i18n::humanize(ui, raw))
}

#[derive(Deserialize, Default)]
pub struct NodeViewQuery {
    /// 직전 동작의 실패 사유 (D-156) — 현재는 `busy` 하나.
    #[serde(default)]
    pub err: Option<String>,
}

pub async fn node_view(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    axum::extract::Query(q): axum::extract::Query<NodeViewQuery>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    let node = sqlx::query_as::<_, NodeView>(
        "SELECT id, title, brief, content, summary, status, char_count, target_chars, order_index, review_reason
         FROM book_nodes WHERE id=$1 AND project_id=$2",
    )
    .bind(nid)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(node) = node else {
        return Ok(Redirect::to(&format!("/studio/{id}/outline")).into_response());
    };
    let mut revs = sqlx::query_as::<_, RevRow>(
        "SELECT id, source, reason, char_length(content)::bigint AS chars, created_at
         FROM book_node_revisions WHERE node_id=$1 ORDER BY id DESC",
    )
    .bind(nid)
    .fetch_all(&state.pool)
    .await?;
    let ui = crate::handlers::ui_lang(&state, &session).await;
    humanize_revs(&ui, &mut revs);
    let reason_h = humanized_reason(&ui, &node.status, &node.review_reason);
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("node", &node);
    ctx.insert("revs", &revs);
    ctx.insert("review_reason_h", &reason_h);
    // 진행 중이라 거부된 동작을 알린다 (D-156) — 조용히 무시하면 "저장했는데 안 됐다"가 된다.
    if q.err.as_deref() == Some("busy") {
        ctx.insert("err_msg", &crate::i18n::translate(&ui, "st.banner.node_busy"));
    }
    ctx.insert("studio_screen", "node");
    Ok(render(&state, "studio/node.html", &ctx)?.into_response())
}

/// GET /studio/{id}/node/{nid}/panel — 모달용 본문 fragment(base 미상속).
/// 목차 화면의 레이어 팝업이 fetch로 가져온다. 폼은 같은 핸들러(edit/regenerate/approve/revert)를 쓴다.
pub async fn node_panel(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Response> {
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let Some(user) = gate(&state, &session).await? else {
        return Ok((axum::http::StatusCode::FORBIDDEN, crate::i18n::translate(&ui, "st.err.forbidden")).into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok((axum::http::StatusCode::NOT_FOUND, crate::i18n::translate(&ui, "st.err.no_project")).into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok((axum::http::StatusCode::FORBIDDEN, crate::i18n::translate(&ui, "st.err.forbidden")).into_response());
    }
    let node = sqlx::query_as::<_, NodeView>(
        "SELECT id, title, brief, content, summary, status, char_count, target_chars, order_index, review_reason
         FROM book_nodes WHERE id=$1 AND project_id=$2",
    )
    .bind(nid)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(node) = node else {
        return Ok((axum::http::StatusCode::NOT_FOUND, crate::i18n::translate(&ui, "st.err.no_section")).into_response());
    };
    let mut revs = sqlx::query_as::<_, RevRow>(
        "SELECT id, source, reason, char_length(content)::bigint AS chars, created_at
         FROM book_node_revisions WHERE node_id=$1 ORDER BY id DESC",
    )
    .bind(nid)
    .fetch_all(&state.pool)
    .await?;
    humanize_revs(&ui, &mut revs);
    let reason_h = humanized_reason(&ui, &node.status, &node.review_reason);
    // 가장 최근 퇴고 잡이 실패(failed)로 끝났으면 모달에 사유 노출 → 백그라운드 실패가 묻히지
    // 않게. (이후 성공한 퇴고가 있으면 최신 잡이 done이라 표시 안 됨 = 잔상 방지.)
    let review_error: Option<String> = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT status, last_error FROM book_jobs WHERE node_id=$1 AND kind='review'
         ORDER BY id DESC LIMIT 1",
    )
    .bind(nid)
    .fetch_optional(&state.pool)
    .await?
    .filter(|(st, _)| st == "failed")
    .and_then(|(_, err)| err);
    // csrf_token이 필요해 page_context를 재사용(나머지 컨텍스트는 fragment에서 미사용).
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("node", &node);
    ctx.insert("revs", &revs);
    ctx.insert("review_error", &review_error);
    ctx.insert("review_reason_h", &reason_h);
    Ok(render(&state, "studio/node_panel.html", &ctx)?.into_response())
}

/// 섹션 order_index 조회(파급 처리용). 없으면 None.
async fn node_order(state: &AppState, id: i64, nid: i64) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar("SELECT order_index FROM book_nodes WHERE id=$1 AND project_id=$2")
        .bind(nid)
        .bind(id)
        .fetch_optional(&state.pool)
        .await?)
}

/// **이 절**이 워커 손에 있는가 (D-156).
///
/// 프로젝트 단위 `project_busy` 는 다른 절을 쓰는 중에도 참이라 편집을 과하게 막는다.
/// 여기서 막아야 하는 것은 "지금 이 절을 쓰고 있는 중"뿐이다 —
/// 노드 상태가 생성/퇴고 중이거나, 이 절의 잡이 실행 중일 때.
async fn node_busy(state: &AppState, project_id: i64, node_id: i64) -> Result<bool> {
    let (busy,): (bool,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM book_nodes
                       WHERE id=$2 AND project_id=$1 AND status IN ('generating','reviewing'))
             OR EXISTS(SELECT 1 FROM book_jobs WHERE node_id=$2 AND status='running')",
    )
    .bind(project_id)
    .bind(node_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(busy)
}

#[derive(Deserialize)]
pub struct NodeContent {
    #[serde(default)]
    pub content: String,
}

/// POST .../edit — 사람이 본문 직접 수정. 버전 보관 + 하류 stale.
pub async fn node_edit(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    Form(form): Form<NodeContent>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 워커가 **이 절을 쓰는 중**이면 저장을 거부한다 (D-156).
                // 예전에는 그대로 저장했다가 LLM 응답이 도착하면 사람의 수정이 덮여 사라졌다
                // (리비전에 남아 복구는 되지만 화면상 "저장했는데 되돌아갔다"로 보인다).
                if node_busy(&state, id, nid).await? {
                    return Ok(Redirect::to(&format!("/studio/{id}/node/{nid}?err=busy")));
                }
                if let Some(oi) = node_order(&state, id, nid).await? {
                    let content = form.content.trim();
                    let cc = content.chars().count() as i64;
                    // 사람이 수정하면 검토 필요 사유는 해소된 것으로 본다(review_reason 비움).
                    sqlx::query("UPDATE book_nodes SET content=$3, char_count=$4, status='drafted', review_reason='', updated_at=now() WHERE id=$2 AND project_id=$1")
                        .bind(id).bind(nid).bind(content).bind(cc)
                        .execute(&state.pool).await?;
                    sqlx::query("INSERT INTO book_node_revisions (node_id, content, source, reason) VALUES ($1,$2,'human','st.rev.edited')")
                        .bind(nid).bind(content)
                        .execute(&state.pool).await?;
                    mark_downstream_stale(&state.pool, id, oi).await?;
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

#[derive(Deserialize)]
pub struct RegenForm {
    /// "outline"이면 목차로 복귀(목차의 절별 "집필" 버튼, D-105). 기본은 절 화면.
    #[serde(default)]
    pub from: Option<String>,
}

/// POST .../regenerate — 이 절만 (다시) 집필(잡 적재). 하류 stale.
/// 목차의 절별 "▶ 집필" 버튼도 이 핸들러를 쓴다(본문 유무 무관 — pending/실패 절 포함).
pub async fn node_regenerate(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    Form(form): Form<RegenForm>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 이미 이 절의 잡이 도는 중이면 새 잡이 들어가지 않는다 — 예전에는 상태만
                // pending 으로 바꿔 놓고 조용히 아무 일도 일어나지 않았다(버튼 무효화, D-156).
                if node_busy(&state, id, nid).await? {
                    let back = match form.from.as_deref() {
                        Some("outline") => format!("/studio/{id}/outline?err=busy"),
                        _ => format!("/studio/{id}/node/{nid}?err=busy"),
                    };
                    return Ok(Redirect::to(&back));
                }
                if let Some(oi) = node_order(&state, id, nid).await? {
                    sqlx::query("UPDATE book_nodes SET status='pending', review_reason='' WHERE id=$1 AND project_id=$2")
                        .bind(nid).bind(id).execute(&state.pool).await?;
                    // 중복 잡 방지
                    sqlx::query(
                        "INSERT INTO book_jobs (project_id, node_id, kind)
                         SELECT $1,$2,'section' WHERE NOT EXISTS
                         (SELECT 1 FROM book_jobs WHERE node_id=$2 AND status IN ('pending','running'))",
                    )
                    .bind(id).bind(nid).execute(&state.pool).await?;
                    // 절 집필 지시는 재개 의사 — 검토 정지(pause_on_review) 상태에서도 바로 처리되게.
                    sqlx::query("UPDATE book_projects SET paused=false WHERE id=$1")
                        .bind(id).execute(&state.pool).await?;
                    mark_downstream_stale(&state.pool, id, oi).await?;
                }
            }
        }
    }
    if form.from.as_deref() == Some("outline") {
        Ok(Redirect::to(&format!("/studio/{id}/outline")))
    } else {
        Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
    }
}

/// POST .../clear — 본문 비우기(D-105). 삭제가 아니라 "리비전 보관 → 비움 → pending".
/// AI 호출 없이 절만 비워 두는 용도. 목차 구조(제목·brief)는 유지되고 하류는 stale.
pub async fn node_clear(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 워커가 이 절을 쓰는 중일 수 있으므로 진행 중엔 거부(삭제와 동일한 보호).
                if project_busy(&state, id).await? {
                    return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
                }
                let row: Option<(String, String, i64)> = sqlx::query_as(
                    "SELECT content, summary, order_index FROM book_nodes
                     WHERE id=$1 AND project_id=$2 AND kind='section'",
                )
                .bind(nid).bind(id).fetch_optional(&state.pool).await?;
                if let Some((content, summary, oi)) = row {
                    if !content.is_empty() {
                        sqlx::query("INSERT INTO book_node_revisions (node_id, content, summary, source, reason) VALUES ($1,$2,$3,'human','st.rev.cleared')")
                            .bind(nid).bind(&content).bind(&summary)
                            .execute(&state.pool).await?;
                        sqlx::query("UPDATE book_nodes SET content='', summary='', char_count=0, status='pending', review_reason='', updated_at=now() WHERE id=$1 AND project_id=$2")
                            .bind(nid).bind(id).execute(&state.pool).await?;
                        // 임베딩도 함께 정리 — 남으면 RAG가 지워진 본문을 계속 참조한다(D-106).
                        // pgvector 미설치 환경엔 테이블이 없으므로 best-effort + 로그(D-101).
                        if let Err(e) = sqlx::query("DELETE FROM book_embeddings WHERE node_id=$1")
                            .bind(nid).execute(&state.pool).await
                        {
                            tracing::warn!("[book] 본문 비우기 임베딩 정리 실패(node {nid}): {e}");
                        }
                        mark_downstream_stale(&state.pool, id, oi).await?;
                    }
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

#[derive(Deserialize)]
pub struct NodeReviewForm {
    /// 이 절 퇴고의 방향 지시(선택).
    #[serde(default)]
    pub directive: Option<String>,
}

/// POST .../review — 이 절만 AI 퇴고(절별, 잡 적재). 작가 지시(directive) 반영.
pub async fn node_review(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    Form(form): Form<NodeReviewForm>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                let directive = form.directive.as_deref().unwrap_or("");
                crate::book::enqueue_review_one(&state.pool, id, nid, directive, "human").await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

/// POST .../approve — 검토 완료(approved).
pub async fn node_approve(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 검토 필요 절도 사람이 확인 후 승인 가능 — 사유는 해소로 본다.
                sqlx::query("UPDATE book_nodes SET status='approved', review_reason='' WHERE id=$1 AND project_id=$2 AND content<>''")
                    .bind(nid).bind(id).execute(&state.pool).await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

/// GET .../revision/{rev} — 지정 버전의 본문을 평문으로(되돌리기 전에 내용 확인용).
/// 페이로드 절약을 위해 버전 목록엔 본문을 안 싣고, 펼칠 때만 이 엔드포인트로 가져온다.
pub async fn node_revision(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid, rev)): Path<(i64, i64, i64)>,
) -> Result<Response> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                let content: Option<String> = sqlx::query_scalar(
                    "SELECT content FROM book_node_revisions WHERE id=$1 AND node_id=$2",
                )
                .bind(rev).bind(nid).fetch_optional(&state.pool).await?;
                if let Some(c) = content {
                    return Ok((
                        [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                        c,
                    )
                        .into_response());
                }
            }
        }
    }
    Ok(axum::http::StatusCode::NOT_FOUND.into_response())
}

/// POST .../revert/{rev} — 지정 버전으로 되돌리기(새 버전으로 기록).
/// 되돌리기는 '복원'이므로 하류를 stale로 만들지 않고, 직전 변경으로 생긴 하류 stale을 해제한다.
pub async fn node_revert(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid, rev)): Path<(i64, i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                let old: Option<(String, String)> = sqlx::query_as(
                    "SELECT content, summary FROM book_node_revisions WHERE id=$1 AND node_id=$2",
                )
                .bind(rev)
                .bind(nid)
                .fetch_optional(&state.pool)
                .await?;
                if let Some((content, summary)) = old {
                    let cc = content.chars().count() as i64;
                    sqlx::query("UPDATE book_nodes SET content=$3, summary=$4, char_count=$5, status='drafted', review_reason='', updated_at=now() WHERE id=$2 AND project_id=$1")
                        .bind(id).bind(nid).bind(&content).bind(&summary).bind(cc)
                        .execute(&state.pool).await?;
                    sqlx::query("INSERT INTO book_node_revisions (node_id, content, summary, source, reason) VALUES ($1,$2,$3,'human','st.rev.reverted')")
                        .bind(nid).bind(&content).bind(&summary)
                        .execute(&state.pool).await?;
                    // 복원이므로 하류를 stale로 만들지 않고, 앞선 변경으로 생긴 하류 stale을 해제(→drafted).
                    if let Some(oi) = node_order(&state, id, nid).await? {
                        sqlx::query(
                            "UPDATE book_nodes SET status='drafted'
                             WHERE project_id=$1 AND order_index>$2 AND kind='section' AND status='stale'",
                        )
                        .bind(id)
                        .bind(oi)
                        .execute(&state.pool)
                        .await?;
                    }
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

// ── /studio/{id}/write — 집필 제어 ────────────────────────────────
#[derive(Deserialize)]
pub struct WriteStartForm {
    /// 지정 시 그 장의 절만 집필/퇴고(장 단위). 비우면 전체.
    #[serde(default)]
    pub chapter: Option<i64>,
    /// 퇴고 시 작가의 추가 지시(방향성). 집필에선 무시. 비우면 기본 4관점만.
    #[serde(default)]
    pub directive: Option<String>,
}

/// POST /studio/{id}/write/start — 미작성/stale 섹션을 잡큐에 적재(워커가 처리).
/// `chapter`가 있으면 그 장만, 없으면 전체. 일시정지 상태였으면 재개도 겸한다.
pub async fn write_start(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    headers: axum::http::HeaderMap,
    Form(form): Form<WriteStartForm>,
) -> Result<Response> {
    let mut started: i64 = 0;
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                started = crate::book::enqueue_sections(&state.pool, id, form.chapter).await? as i64;
            }
        }
    }
    // fetch 제출(X-Requested-With: fetch)이면 JSON만 반환 → 프런트가 페이지 이동 없이
    // 토스트로 알리고 그 자리에서 진행(WebSocket)을 본다(스크롤 상단 점프 방지).
    let is_fetch = headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("fetch"))
        .unwrap_or(false);
    if is_fetch {
        Ok(axum::Json(serde_json::json!({ "started": started })).into_response())
    } else {
        // JS 미사용 폴백: 적재 건수를 배너로 전달하며 목차 화면으로.
        Ok(Redirect::to(&format!("/studio/{id}/outline?started={started}")).into_response())
    }
}

/// POST /studio/{id}/review/start — 완료된 절을 AI 퇴고 잡으로 적재(워커가 처리).
/// `chapter`가 있으면 그 장만. write_start와 같은 fetch/리다이렉트 패턴.
pub async fn review_start(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    headers: axum::http::HeaderMap,
    Form(form): Form<WriteStartForm>,
) -> Result<Response> {
    let mut started: i64 = 0;
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                let directive = form.directive.as_deref().unwrap_or("");
                started = crate::book::enqueue_reviews(&state.pool, id, form.chapter, directive, "human").await? as i64;
            }
        }
    }
    let is_fetch = headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("fetch"))
        .unwrap_or(false);
    if is_fetch {
        Ok(axum::Json(serde_json::json!({ "started": started })).into_response())
    } else {
        Ok(Redirect::to(&format!("/studio/{id}/outline?started={started}")).into_response())
    }
}

/// POST /studio/{id}/write/pause|resume|stop —
/// pause/resume: paused 토글. stop: 대기 잡을 비우고 집필 중단(작성된 본문은 보존).
pub async fn write_pause(
    State(state): State<AppState>,
    session: Session,
    Path((id, action)): Path<(i64, String)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                match action.as_str() {
                    "stop" => {
                        // 종료 = 완전 정지: 대기·진행 잡을 모두 취소하고, 진행 중이던 절 상태를
                        // 안정 상태로 되돌린다(생성 중→대기, 퇴고 중→초안 — 워커 기동 시 고아 회수와
                        // 동일). 이렇게 해야 '진행 중' 잔여가 남지 않아 이후 목차/프로젝트 삭제가 가능.
                        // 이미 작성된 본문은 보존한다.
                        sqlx::query("DELETE FROM book_jobs WHERE project_id=$1 AND status IN ('pending','running')")
                            .bind(id)
                            .execute(&state.pool)
                            .await?;
                        sqlx::query("UPDATE book_nodes SET status='pending' WHERE project_id=$1 AND status='generating'")
                            .bind(id)
                            .execute(&state.pool)
                            .await?;
                        sqlx::query("UPDATE book_nodes SET status='drafted' WHERE project_id=$1 AND status='reviewing'")
                            .bind(id)
                            .execute(&state.pool)
                            .await?;
                        sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
                            .bind(id)
                            .execute(&state.pool)
                            .await?;
                    }
                    "pause" => {
                        sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
                            .bind(id)
                            .execute(&state.pool)
                            .await?;
                    }
                    _ => {
                        // resume
                        sqlx::query("UPDATE book_projects SET paused=false WHERE id=$1")
                            .bind(id)
                            .execute(&state.pool)
                            .await?;
                    }
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}")))
}

#[derive(Deserialize)]
pub struct NodeAddForm {
    /// "part" | "chapter" | "section"
    #[serde(default)]
    pub kind: String,
    /// section이면 소속 장 id
    #[serde(default)]
    pub parent_id: Option<i64>,
    /// 이 절 **바로 뒤에** 삽입(D-105 중간 삽입). parent는 그 절을 따른다(고아 절 포함).
    #[serde(default)]
    pub after: Option<i64>,
    /// part 전용: 이 장 **바로 위에** 권 구분자를 꽂는다("여기부터 새 권", D-108).
    #[serde(default)]
    pub before: Option<i64>,
    #[serde(default)]
    pub title: String,
}

/// POST /studio/{id}/outline/add — 권/장/절을 수동 추가.
/// `after`(절)=그 절 바로 뒤 삽입(D-105), `before`(권)=그 장 바로 위에 구분자(D-108).
pub async fn node_add(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<NodeAddForm>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 빈 제목의 기본값도 생성 시점 UI 언어로 (D-093 후속).
                let ui = crate::handlers::ui_lang(&state, &session).await;
                if form.kind == "part" {
                    // 권 = 선형 흐름에 꽂는 구분자(책갈피, D-108). 소속은 위치가 결정하므로
                    // "이 장부터 새 권" = 그 장 바로 위에 삽입. before 없으면 맨 끝.
                    let pos: Option<i64> = match form.before {
                        Some(anchor) => sqlx::query_scalar(
                            "SELECT order_index FROM book_nodes
                             WHERE id=$1 AND project_id=$2 AND kind IN ('chapter','part')",
                        )
                        .bind(anchor)
                        .bind(id)
                        .fetch_optional(&state.pool)
                        .await?,
                        None => Some(
                            sqlx::query_scalar::<_, i64>(
                                "SELECT COALESCE(MAX(order_index), -1) + 1 FROM book_nodes WHERE project_id=$1",
                            )
                            .bind(id)
                            .fetch_one(&state.pool)
                            .await?,
                        ),
                    };
                    if let Some(pos) = pos {
                        sqlx::query("UPDATE book_nodes SET order_index = order_index + 1 WHERE project_id=$1 AND order_index >= $2")
                            .bind(id).bind(pos).execute(&state.pool).await?;
                        let t = if form.title.trim().is_empty() { crate::i18n::translate(&ui, "st.new_part") } else { form.title.trim().to_string() };
                        sqlx::query(
                            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title)
                             VALUES ($1, NULL, $2, 0, 'part', $3)",
                        )
                        .bind(id).bind(pos).bind(t)
                        .execute(&state.pool).await?;
                    }
                } else if form.kind == "section" && form.after.is_some() {
                    // 기준 절 바로 뒤 삽입 — parent(장/고아)를 기준 절에서 물려받는다.
                    let anchor: Option<(i64, Option<i64>)> = sqlx::query_as(
                        "SELECT order_index, parent_id FROM book_nodes
                         WHERE id=$1 AND project_id=$2 AND kind='section'",
                    )
                    .bind(form.after)
                    .bind(id)
                    .fetch_optional(&state.pool)
                    .await?;
                    if let Some((aoi, aparent)) = anchor {
                        let pos = aoi + 1;
                        sqlx::query("UPDATE book_nodes SET order_index = order_index + 1 WHERE project_id=$1 AND order_index >= $2")
                            .bind(id).bind(pos).execute(&state.pool).await?;
                        let t = if form.title.trim().is_empty() { crate::i18n::translate(&ui, "st.new_section") } else { form.title.trim().to_string() };
                        sqlx::query(
                            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, target_chars, status)
                             VALUES ($1,$2,$3,1,'section',$4,2000,'pending')",
                        )
                        .bind(id).bind(aparent).bind(pos).bind(t)
                        .execute(&state.pool).await?;
                    }
                } else if form.kind == "section" {
                    // 소속 장이 이 프로젝트의 chapter인지 확인
                    if let Some(chap) = form.parent_id {
                        let chap_oi: Option<i64> = sqlx::query_scalar(
                            "SELECT order_index FROM book_nodes WHERE id=$1 AND project_id=$2 AND kind='chapter'",
                        )
                        .bind(chap)
                        .bind(id)
                        .fetch_optional(&state.pool)
                        .await?;
                        if let Some(co) = chap_oi {
                            // 삽입 위치 = 그 장의 마지막 절 다음(없으면 장 바로 뒤)
                            let pos: i64 = sqlx::query_scalar(
                                "SELECT COALESCE(MAX(order_index), $2) + 1 FROM book_nodes WHERE parent_id=$1",
                            )
                            .bind(chap)
                            .bind(co)
                            .fetch_one(&state.pool)
                            .await?;
                            sqlx::query("UPDATE book_nodes SET order_index = order_index + 1 WHERE project_id=$1 AND order_index >= $2")
                                .bind(id).bind(pos).execute(&state.pool).await?;
                            let t = if form.title.trim().is_empty() { crate::i18n::translate(&ui, "st.new_section") } else { form.title.trim().to_string() };
                            sqlx::query(
                                "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, target_chars, status)
                                 VALUES ($1,$2,$3,1,'section',$4,2000,'pending')",
                            )
                            .bind(id).bind(chap).bind(pos).bind(t)
                            .execute(&state.pool).await?;
                        }
                    }
                } else {
                    // 새 장은 맨 끝
                    let pos: i64 = sqlx::query_scalar(
                        "SELECT COALESCE(MAX(order_index), -1) + 1 FROM book_nodes WHERE project_id=$1",
                    )
                    .bind(id)
                    .fetch_one(&state.pool)
                    .await?;
                    let t = if form.title.trim().is_empty() { crate::i18n::translate(&ui, "st.new_chapter") } else { form.title.trim().to_string() };
                    sqlx::query(
                        "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title) VALUES ($1, NULL, $2, 0, 'chapter', $3)",
                    )
                    .bind(id).bind(pos).bind(t)
                    .execute(&state.pool).await?;
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

/// POST /studio/{id}/outline/node/{nid}/delete — 절/장 삭제(장이면 하위 절 CASCADE).
/// 중간 절/장을 지우면 그 뒤 완료 절들은 삭제된 맥락 위에 쓰인 글이 되므로 stale 표시(D-105
/// — 수정·재생성과 동일한 파급 규칙. 삭제만 표시가 없던 비일관 해소).
pub async fn node_delete(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 안전장치: 집필/퇴고 진행 중이면 삭제 거부(워커가 처리 중인 노드 보호).
                if project_busy(&state, id).await? {
                    return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
                }
                // 권 구분자 삭제(D-108)는 내용 순서가 안 바뀌므로(책갈피만 뽑음) 파급 없음.
                let kind: Option<String> =
                    sqlx::query_scalar("SELECT kind FROM book_nodes WHERE id=$2 AND project_id=$1")
                        .bind(id)
                        .bind(nid)
                        .fetch_optional(&state.pool)
                        .await?;
                let is_part = kind.as_deref() == Some("part");
                // 삭제 전에 서브트리(장이면 하위 절 포함)의 마지막 order를 잡아 파급 기준으로.
                let max_oi: Option<i64> = sqlx::query_scalar(
                    "SELECT MAX(order_index) FROM book_nodes WHERE project_id=$1 AND (id=$2 OR parent_id=$2)",
                )
                .bind(id)
                .bind(nid)
                .fetch_one(&state.pool)
                .await?;
                // 서브트리에 붙은 표지·BGM 파일 정리(D-108 ③) — 행은 CASCADE로 사라지므로 먼저.
                let subtree: Vec<i64> = sqlx::query_scalar(
                    "SELECT id FROM book_nodes WHERE project_id=$1 AND (id=$2 OR parent_id=$2)",
                )
                .bind(id)
                .bind(nid)
                .fetch_all(&state.pool)
                .await?;
                enqueue_media_files(&state.pool, id, Some(&subtree), false).await?;
                sqlx::query("DELETE FROM book_nodes WHERE id=$2 AND project_id=$1")
                    .bind(id)
                    .bind(nid)
                    .execute(&state.pool)
                    .await?;
                if !is_part {
                    if let Some(oi) = max_oi {
                        mark_downstream_stale(&state.pool, id, oi).await?;
                    }
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

#[derive(Deserialize)]
pub struct MoveForm {
    /// "up" | "down"
    #[serde(default)]
    pub dir: String,
}

/// POST /studio/{id}/outline/node/{nid}/move — 절/장 순서 이동(D-105).
/// 규칙 계산은 순수 함수([`crate::book::plan_move`])가, 반영은 트랜잭션 renumber가 담당.
/// 이동 지점 이후 완료 절은 stale(순서가 바뀌면 이어쓰기 맥락도 달라지므로).
pub async fn node_move(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    Form(form): Form<MoveForm>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 워커가 order_index 기반으로 컨텍스트를 조립하므로 진행 중 이동은 거부.
                if project_busy(&state, id).await? {
                    return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
                }
                let rows: Vec<(i64, String, Option<i64>)> = sqlx::query_as(
                    "SELECT id, kind, parent_id FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
                )
                .bind(id)
                .fetch_all(&state.pool)
                .await?;
                let items: Vec<crate::book::OutlineItem> = rows
                    .into_iter()
                    .map(|(nid, kind, parent_id)| crate::book::OutlineItem {
                        id: nid,
                        kind: crate::book::NodeKind::from_db(&kind),
                        parent_id,
                    })
                    .collect();
                if let Some(new_ids) = crate::book::plan_move(&items, nid, form.dir == "up") {
                    if crate::book::first_changed_pos(&items, &new_ids).is_some() {
                        let mut tx = state.pool.begin().await?;
                        for (pos, node_id) in new_ids.iter().enumerate() {
                            sqlx::query("UPDATE book_nodes SET order_index=$3 WHERE id=$2 AND project_id=$1")
                                .bind(id)
                                .bind(node_id)
                                .bind(pos as i64)
                                .execute(&mut *tx)
                                .await?;
                        }
                        tx.commit().await?;
                        // 파급(stale)은 **절의 상대 순서**가 바뀐 경우에만 — 권 구분자만 움직인
                        // 이동은 이야기 흐름이 그대로라 제외한다(D-108).
                        if let Some(first) = crate::book::first_changed_section_pos(&items, &new_ids) {
                            mark_downstream_stale(&state.pool, id, first as i64 - 1).await?;
                        }
                    }
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

