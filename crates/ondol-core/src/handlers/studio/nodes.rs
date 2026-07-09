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

pub async fn node_view(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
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
        "SELECT id, title, brief, content, summary, status, char_count, target_chars, order_index
         FROM book_nodes WHERE id=$1 AND project_id=$2",
    )
    .bind(nid)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(node) = node else {
        return Ok(Redirect::to(&format!("/studio/{id}/outline")).into_response());
    };
    let revs = sqlx::query_as::<_, RevRow>(
        "SELECT id, source, reason, char_length(content)::bigint AS chars, created_at
         FROM book_node_revisions WHERE node_id=$1 ORDER BY id DESC",
    )
    .bind(nid)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("node", &node);
    ctx.insert("revs", &revs);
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
        "SELECT id, title, brief, content, summary, status, char_count, target_chars, order_index
         FROM book_nodes WHERE id=$1 AND project_id=$2",
    )
    .bind(nid)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(node) = node else {
        return Ok((axum::http::StatusCode::NOT_FOUND, crate::i18n::translate(&ui, "st.err.no_section")).into_response());
    };
    let revs = sqlx::query_as::<_, RevRow>(
        "SELECT id, source, reason, char_length(content)::bigint AS chars, created_at
         FROM book_node_revisions WHERE node_id=$1 ORDER BY id DESC",
    )
    .bind(nid)
    .fetch_all(&state.pool)
    .await?;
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
                if let Some(oi) = node_order(&state, id, nid).await? {
                    let content = form.content.trim();
                    let cc = content.chars().count() as i64;
                    sqlx::query("UPDATE book_nodes SET content=$3, char_count=$4, status='drafted', updated_at=now() WHERE id=$2 AND project_id=$1")
                        .bind(id).bind(nid).bind(content).bind(cc)
                        .execute(&state.pool).await?;
                    sqlx::query("INSERT INTO book_node_revisions (node_id, content, source, reason) VALUES ($1,$2,'human','직접 수정')")
                        .bind(nid).bind(content)
                        .execute(&state.pool).await?;
                    mark_downstream_stale(&state.pool, id, oi).await?;
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

/// POST .../regenerate — 이 절만 다시 집필(잡 적재). 하류 stale.
pub async fn node_regenerate(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                if let Some(oi) = node_order(&state, id, nid).await? {
                    sqlx::query("UPDATE book_nodes SET status='pending' WHERE id=$1 AND project_id=$2")
                        .bind(nid).bind(id).execute(&state.pool).await?;
                    // 중복 잡 방지
                    sqlx::query(
                        "INSERT INTO book_jobs (project_id, node_id, kind)
                         SELECT $1,$2,'section' WHERE NOT EXISTS
                         (SELECT 1 FROM book_jobs WHERE node_id=$2 AND status IN ('pending','running'))",
                    )
                    .bind(id).bind(nid).execute(&state.pool).await?;
                    mark_downstream_stale(&state.pool, id, oi).await?;
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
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
                crate::book::enqueue_review_one(&state.pool, id, nid, directive).await?;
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
                sqlx::query("UPDATE book_nodes SET status='approved' WHERE id=$1 AND project_id=$2 AND content<>''")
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
                    sqlx::query("UPDATE book_nodes SET content=$3, summary=$4, char_count=$5, status='drafted', updated_at=now() WHERE id=$2 AND project_id=$1")
                        .bind(id).bind(nid).bind(&content).bind(&summary).bind(cc)
                        .execute(&state.pool).await?;
                    sqlx::query("INSERT INTO book_node_revisions (node_id, content, summary, source, reason) VALUES ($1,$2,$3,'human','되돌리기')")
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
                started = crate::book::enqueue_reviews(&state.pool, id, form.chapter, directive).await? as i64;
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
    /// "chapter" | "section"
    #[serde(default)]
    pub kind: String,
    /// section이면 소속 장 id
    #[serde(default)]
    pub parent_id: Option<i64>,
    #[serde(default)]
    pub title: String,
}

/// POST /studio/{id}/outline/add — 장 또는 절을 수동 추가(장별 절 수 개별 조절).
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
                if form.kind == "section" {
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
                sqlx::query("DELETE FROM book_nodes WHERE id=$2 AND project_id=$1")
                    .bind(id)
                    .bind(nid)
                    .execute(&state.pool)
                    .await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

