use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::handlers::{page_context, render};
use crate::error::Result;
use crate::AppState;
use super::*;

/// 목차를 다시 만들면 사라질 원고가 있는 절의 수 — 확정하지 않은 초안도 센다.
fn written_count(stamps: &[crate::book::SectionStamp]) -> usize {
    stamps.iter().filter(|s| s.written).count()
}

// ── /studio/{id}/outline — 목차 ───────────────────────────────────
#[derive(Serialize, sqlx::FromRow, Clone)]
pub(super) struct NodeRow {
    id: i64,
    parent_id: Option<i64>,
    order_index: i64,
    depth: i64,
    kind: String,
    title: String,
    brief: String,
    status: String,
    char_count: i64,
    target_chars: i64,
    /// needs_review 사유(D-105) — DB의 key␟params를 핸들러에서 표시 언어로 humanize해 담는다.
    review_reason: String,
}

/// 목차를 "장 + 그 장의 절들"로 묶어 템플릿이 장→절목록→장푸터 순으로 그리게 한다.
#[derive(Serialize)]
struct ChapterGroup {
    chapter: Option<NodeRow>, // 장 없는(고아) 절 묶음이면 None
    sections: Vec<NodeRow>,
}

/// 권(구분자) + 소속 장 묶음 (D-108). 권 없는 목차는 무명 권 하나.
#[derive(Serialize)]
pub(super) struct VolumeGroup {
    part: Option<NodeRow>,
    groups: Vec<ChapterGroup>,
}

/// 목차의 모든 행 — 본문은 싣지 않는다. 검토 사유는 표시 언어로 바꿔 담는다.
pub(super) async fn load_outline(state: &AppState, ui: &str, project_id: i64) -> Result<Vec<NodeRow>> {
    let mut nodes = sqlx::query_as::<_, NodeRow>(
        "SELECT id, parent_id, order_index, depth, kind, title, brief, status, char_count, target_chars, review_reason
         FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;
    // needs_review 사유를 표시 언어로(D-105). 다른 상태의 잔여 사유는 노출하지 않는다.
    for n in &mut nodes {
        if n.status == "needs_review" && !n.review_reason.is_empty() {
            n.review_reason = crate::i18n::humanize(ui, &n.review_reason);
        } else {
            n.review_reason.clear();
        }
    }
    Ok(nodes)
}

/// 권›장›절 3단 묶음(D-108) — 규칙은 순수 함수(`group_outline`), 여기선 행 매핑만.
pub(super) fn group_volumes(nodes: &[NodeRow]) -> Vec<VolumeGroup> {
    let kinds: Vec<crate::book::NodeKind> =
        nodes.iter().map(|n| crate::book::NodeKind::from_db(&n.kind)).collect();
    crate::book::group_outline(&kinds)
        .into_iter()
        .map(|v| VolumeGroup {
            part: v.part.map(|i| nodes[i].clone()),
            groups: v
                .chapters
                .into_iter()
                .map(|c| ChapterGroup {
                    chapter: c.chapter.map(|i| nodes[i].clone()),
                    sections: c.sections.into_iter().map(|i| nodes[i].clone()).collect(),
                })
                .collect(),
        })
        .collect()
}

/// 절 수와 그중 끝난 절 수 — 회차 목록과 머리줄의 "3/5 완료" (D-335).
pub(super) fn section_counts(nodes: &[NodeRow]) -> (usize, usize) {
    let sections = || nodes.iter().filter(|n| n.kind == "section");
    (sections().count(), sections().filter(|n| crate::book::is_complete_status(&n.status)).count())
}

#[derive(Deserialize)]
pub struct OutlineQuery {
    #[serde(default)]
    pub err: Option<String>,
    /// write_start 직후 안내 배너용("이 장 AI로 쓰기"/"이어가기"를 눌러 큐에 적재했음).
    #[serde(default)]
    pub started: Option<i64>,
    /// 목차를 고쳐 공개 범위가 줄었을 때 — 몇 개에서 몇 개로 (D-332).
    #[serde(default)]
    pub upto_from: Option<i64>,
    #[serde(default)]
    pub upto_to: Option<i64>,
}

pub async fn outline(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
    axum::extract::Query(q): axum::extract::Query<OutlineQuery>,
) -> Result<Response> {
    let id = project.id;
    // 목차 생성 실패 사유를 사람이 읽을 수 있는 안내로 (카탈로그 키 → 현재 UI 언어; D-093 후속).
    let err_key = q.err.as_deref().and_then(|e| match e {
        "ai" => Some("st.banner.err_ai"),
        "gen" => Some("st.banner.err_gen"),
        "quota" => Some("st.banner.err_quota"), // D-149: 일일 예산 소진(모델 장애와 구분)
        "parse" => Some("st.banner.err_parse"),
        "busy" => Some("st.banner.err_busy"),
        "has_content" => Some("st.banner.has_content"),
        "crit_empty" => Some("st.banner.crit_empty"),
        "crit_hidden" => Some("st.banner.crit_hidden"),
        "media_type" => Some("st.banner.media_type"),
        "media_size" => Some("st.banner.media_size"),
        _ => None,
    });
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let err_msg = err_key.map(|k| crate::i18n::translate(&ui, k));
    // 목차 생성 잡 상태(D-109) — pending/running이면 진행 배너(+폴링), failed면 실패 배너.
    // 다음 생성 요청이 지난 잡을 지우므로 항상 "최근 시도"만 보인다.
    let gen_job: Option<(String, String)> = sqlx::query_as(
        "SELECT status, last_error FROM book_jobs WHERE project_id=$1 AND kind='outline' ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let gen_state = gen_job.as_ref().map(|(s, _)| s.clone()).unwrap_or_else(|| "none".into());
    let gen_error = match &gen_job {
        Some((s, e)) if s == "failed" && e == crate::book::OUTLINE_MANUSCRIPT_CHANGED => {
            Some(crate::i18n::translate(&ui, e))
        }
        Some((s, e)) if s == "failed" => {
            Some(crate::i18n::translate(&ui, "st.banner.gen_job_failed").replace("{err}", e))
        }
        _ => None,
    };
    let nodes = load_outline(&state, &ui, id).await?;
    let volumes = group_volumes(&nodes);
    // 완료 수와 진행 줄의 초기값(D-106) — 이후 갱신은 WS/폴링이 담당.
    let (list_all, list_done) = section_counts(&nodes);
    let strip_current = nodes
        .iter()
        .find(|n| n.kind == "section" && (n.status == "generating" || n.status == "reviewing"))
        .cloned();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("nodes", &nodes);
    ctx.insert("volumes", &volumes);
    ctx.insert("list_all", &list_all);
    ctx.insert("list_done", &list_done);
    ctx.insert("strip_current", &strip_current);
    // 장별 최신 비평(D-107) — 장 푸터에 표시, "지적된 절만 퇴고" 버튼의 근거.
    ctx.insert("critiques", &super::latest_critiques(&state, id).await?);
    // 표지·BGM(D-108 ③) — 권/장/절 ⚙ 설정의 현재 첨부 표시용.
    ctx.insert("media", &super::media_map(&state, id).await?);
    ctx.insert("err_msg", &err_msg);
    ctx.insert("err_kind", &q.err);
    if let Some((from, to)) = q.upto_from.zip(q.upto_to) {
        let text = crate::i18n::translate(&ui, "st.range_shrunk").replace("{from}", &from.to_string()).replace("{to}", &to.to_string());
        ctx.insert("range_shrunk", &text);
    }
    ctx.insert("gen_state", &gen_state);
    // 목차 재생성이 지울 집필 분량 — 0보다 크면 확인 체크박스를 노출한다 (D-138)
    let written_sections = written_count(&crate::book::manuscript_stamps(&state.pool, id).await?);
    ctx.insert("written_sections", &written_sections);
    if written_sections > 0 {
        // 보간은 Rust 에서 — Tera `replace` 는 문자열 인자만 받는다 (D-093 보간 규약)
        let ui = crate::handlers::ui_lang(&state, &session).await;
        let msg = crate::i18n::translate(&ui, "st.gen_outline_confirm")
            .replace("{n}", &written_sections.to_string());
        ctx.insert("gen_confirm_msg", &msg);
    }
    ctx.insert("gen_error", &gen_error);
    ctx.insert("started", &q.started);
    ctx.insert("studio_screen", "outline");
    // 집필 화면에서 확정하고 뒤로 와도 새로 받게 한다 — 담아 둔 옛 상태가 보이지 않게 (D-335).
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], render(&state, "studio/outline.html", &ctx)?).into_response())
}

#[derive(sqlx::FromRow, Serialize)]
struct NodeStatus {
    id: i64,
    status: String,
    char_count: i64,
    /// 본문의 판 — 편집기가 "워커가 새 글을 넣었다"를 안다 (D-313).
    content_version: i64,
    /// needs_review 사유(D-105, humanize 완료). WS 스냅샷 경로는 요청 언어를 모르므로 None
    /// — 프런트가 needs_review를 보면 폴링(요청 언어 적용)으로 사유를 채운다.
    review_reason: Option<String>,
}

/// GET .../outline/status — 절별 status/char_count(+검토 사유)를 가볍게 JSON으로.
/// outline 화면이 폴링해 집필 진행(대기→생성 중→완료)을 새로고침 없이 반영한다.
pub async fn outline_status(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    // 여기만 `StudioProject` 추출기를 쓰지 않는다 (D-231) — 인가 실패의 **모양이 클라이언트
    // 계약**이기 때문이다. 이 응답은 `outline.html` 의 폴링 루프가 `r.json()` 으로 읽고
    // `.some()` 을 돌린다. 추출기의 리다이렉트를 받으면 파싱이 깨져 폴링이 멎지 않는다.
    // 빈 목록은 "진행 중인 것이 없다" = 폴링 종료라, 세션이 끊겨도 조용히 멈춘다.
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(axum::Json(Vec::<NodeStatus>::new()).into_response());
    }
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let rows: Vec<(i64, String, i64, i64, String)> = sqlx::query_as(
        "SELECT id, status, char_count, content_version, review_reason FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let rows: Vec<NodeStatus> = rows
        .into_iter()
        .map(|(nid, status, char_count, content_version, reason)| {
            let review_reason = (status == "needs_review" && !reason.is_empty())
                .then(|| crate::i18n::humanize(&ui, &reason));
            NodeStatus { id: nid, status, char_count, content_version, review_reason }
        })
        .collect();
    Ok(axum::Json(rows).into_response())
}

async fn node_status_snapshot(state: &AppState, id: i64) -> Vec<NodeStatus> {
    sqlx::query_as::<_, (i64, String, i64, i64)>(
        "SELECT id, status, char_count, content_version FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(nid, status, char_count, content_version)| NodeStatus { id: nid, status, char_count, content_version, review_reason: None })
    .collect()
}

/// GET .../outline/ws — 집필 진행 실시간 푸시(WebSocket, D-070).
/// 연결 즉시 현재 스냅샷(배열)을 보낸 뒤, 워커가 발신하는 절 상태 변화를 객체로 스트리밍한다.
/// 폴링(`/outline/status`)은 폴백으로 유지 — WS 실패/종료 시 프런트가 자동 전환.
pub async fn outline_ws(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> Result<Response> {
    let id = project.id;
    let rx = state.book_progress.subscribe();
    Ok(ws.on_upgrade(move |socket| outline_ws_loop(socket, state, id, rx)))
}

async fn outline_ws_loop(
    mut socket: axum::extract::ws::WebSocket,
    state: AppState,
    project_id: i64,
    mut rx: tokio::sync::broadcast::Receiver<crate::book::ProgressEvent>,
) {
    use axum::extract::ws::Message;
    // 연결 직후 현재 스냅샷(배열) — 클라이언트가 즉시 동기화.
    if let Ok(txt) = serde_json::to_string(&node_status_snapshot(&state, project_id).await) {
        if socket.send(Message::Text(txt.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) if ev.project_id == project_id => {
                    if let Ok(txt) = serde_json::to_string(&ev) {
                        if socket.send(Message::Text(txt.into())).await.is_err() { break; }
                    }
                }
                Ok(_) => {} // 다른 프로젝트 이벤트 무시
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    // 밀리면 전체 스냅샷 재전송으로 복구.
                    if let Ok(txt) = serde_json::to_string(&node_status_snapshot(&state, project_id).await) {
                        if socket.send(Message::Text(txt.into())).await.is_err() { break; }
                    }
                }
                Err(_) => break, // 채널 닫힘
            },
            // 클라이언트가 닫으면(또는 핑) 종료 처리.
            msg = socket.recv() => match msg {
                Some(Ok(_)) => {}
                _ => break,
            },
        }
    }
}

/// 빈 문자열("")을 None으로 역직렬화. HTML number 입력을 비우면 브라우저가 `name=`(빈 값)으로
/// 보내는데, `Option<i64>`는 ""를 i64로 파싱하려다 **폼 전체가 실패**한다(장수·절수 비운 자동
/// 목차 생성이 안 되던 원인). 비었으면 None, 값이 있으면 파싱.
pub(super) fn empty_string_as_none<'de, D>(d: D) -> std::result::Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let opt: Option<String> = serde::Deserialize::deserialize(d)?;
    Ok(opt.and_then(|s| {
        let t = s.trim();
        if t.is_empty() { None } else { t.parse().ok() }
    }))
}

#[derive(Deserialize)]
pub struct OutlineGenForm {
    /// 권 수(선택, D-108) — 지정 시 생성된 장들을 균등 분할해 권 구분자를 꽂는다.
    /// 모델 스키마는 그대로(검증된 chapters 스키마) — 권은 책갈피라 경계·제목은
    /// 생성 후 목차에서 자유롭게 조정한다.
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub parts: Option<i64>,
    /// 장 수(비우면 자동)
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub chapters: Option<i64>,
    /// 장당 절 수(비우면 자동)
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub sections_per: Option<i64>,
    /// 절당 목표 글자수(기본 2000)
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub chars_per: Option<i64>,
    /// 집필된 본문이 있어도 재생성(=전부 삭제)을 강행한다는 명시적 확인 (D-138).
    /// 체크박스 미전송이면 false — 기본은 **보호**다.
    #[serde(default, deserialize_with = "checkbox_on")]
    pub confirm: bool,
}

/// HTML 체크박스("on"/미전송)를 bool 로. 폼은 체크 안 하면 필드 자체를 보내지 않는다.
pub(super) fn checkbox_on<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    use serde::Deserialize;
    let v = Option::<String>::deserialize(d)?;
    Ok(matches!(v.as_deref(), Some("on" | "1" | "true")))
}

pub async fn outline_generate(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject,
    Form(form): Form<OutlineGenForm>,
) -> Result<Redirect> {
    let id = project.id;
    // 진행 중 보호 (D-138) — 워커가 `DELETE FROM book_nodes` 후 새 목차를 넣으므로,
    // 이 핸들러는 clear/delete/move/reset 과 같은 계열의 **파괴적 조작**이다.
    // 그런데 유일하게 busy 가드가 없어, 집필 중에 눌리면 워커가 처리하던 노드가 사라졌다.
    if project_busy(&state, id).await? {
        return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
    }

    // 집필된 본문 보호 (D-138) — 목차 재생성은 기존 노드를 전부 지운다(리비전도 CASCADE 로 함께).
    // 이미 쓴 원고가 있으면 명시적 확인(`confirm=1`) 없이는 진행하지 않는다.
    // 200절짜리 책이 클릭 한 번에 복구 불가로 사라지던 경로다.
    let manuscript = crate::book::manuscript_stamps(&state.pool, id).await?;
    let written = written_count(&manuscript);
    if written > 0 && !form.confirm {
        tracing::warn!(project = id, written, "목차 재생성 보류 — 집필된 절이 있어 확인 필요");
        return Ok(Redirect::to(&format!("/studio/{id}/outline?err=has_content&n={written}")));
    }
    // 프리셋 미배정은 지금 바로 안내(잡을 넣어봐야 실패만 쌓인다).
    if studio_preset_opt(&state, "planner").await.is_none() {
        return Ok(Redirect::to(&format!("/studio/{id}/outline?err=ai")));
    }
    // 목차 생성은 책 전체 구조를 만드는 가장 긴 LLM 호출 — HTTP 안에서 돌리면 타임아웃되기
    // 쉬워 잡 큐로 넘긴다(D-109). 파라미터는 directive에 JSON으로 실어 워커가 복원한다.
    // 이미 대기/실행 중이면 중복 적재하지 않는다(화면 배너가 진행을 안내).
    let (active,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND kind='outline' AND status IN ('pending','running')",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    if active == 0 {
        let params = crate::book::OutlineGenParams {
            parts: form.parts,
            chapters: form.chapters,
            sections_per: form.sections_per,
            chars_per: form.chars_per,
            manuscript: Some(manuscript),
        };
        let directive = serde_json::to_string(&params).unwrap_or_default();
        let mut tx = state.pool.begin().await?;
        // 지난 생성 잡(done/failed)은 정리 — gen-status/배너가 항상 최신 시도를 가리키게.
        sqlx::query("DELETE FROM book_jobs WHERE project_id=$1 AND kind='outline'")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO book_jobs (project_id, kind, directive) VALUES ($1, 'outline', $2)")
            .bind(id)
            .bind(&directive)
            .execute(&mut *tx)
            .await?;
        // 워커는 paused 프로젝트를 건너뛰므로 해제(생성 요청은 명시적 사용자 행동).
        sqlx::query("UPDATE book_projects SET paused=false WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

/// GET /studio/{id}/outline/gen-status — 목차 생성 잡 상태를 가볍게 JSON으로.
/// 생성 배너의 폴링용: pending/running이 아니게 되면 프런트가 새로고침한다.
pub async fn outline_gen_status(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<axum::response::Response> {
    let none = || axum::Json(serde_json::json!({"state": "none"})).into_response();
    // `outline_status` 와 같은 이유로 추출기를 쓰지 않는다 (D-231) — "잡 없음"으로 답하면
    // 배너 폴링이 스스로 멈추고 새로고침해 로그인 화면으로 간다. 리다이렉트면 3초마다 계속 돈다.
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(none());
    }
    let st: Option<(String,)> = sqlx::query_as(
        "SELECT status FROM book_jobs WHERE project_id=$1 AND kind='outline' ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let state_str = st.map(|(s,)| s).unwrap_or_else(|| "none".into());
    Ok(axum::Json(serde_json::json!({"state": state_str})).into_response())
}

#[derive(Deserialize)]
pub struct NodeEdit {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub brief: String,
    /// 목표 글자수(선택) — 비우면 유지. + 삽입 절의 기본 2000자를 조정할 수 있게(D-107).
    #[serde(default)]
    pub target_chars: Option<i64>,
}

/// POST /studio/{id}/outline/node/{nid} — 절/장 제목·brief·목표 글자수 수정.
pub async fn node_update(
    State(state): State<AppState>,
    Path((id, nid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
    Form(form): Form<NodeEdit>,
) -> Result<Redirect> {
    // 목표 분량은 상식 범위로 클램프(목차 생성 폼의 최소 300자와 동일 하한).
    let target = form.target_chars.filter(|n| *n > 0).map(|n| n.clamp(300, 100_000));
    sqlx::query(
        "UPDATE book_nodes SET title=$3, brief=$4, target_chars=COALESCE($5, target_chars)
         WHERE id=$2 AND project_id=$1",
    )
    .bind(id)
    .bind(nid)
    .bind(form.title.trim())
    .bind(form.brief.trim())
    .bind(target)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

pub async fn outline_clear(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject,
) -> Result<Redirect> {
    let id = project.id;

    // 안전장치: 집필/퇴고 진행 중이면 삭제 거부.
    if project_busy(&state, id).await? {
        return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
    }
    let mut tx = state.pool.begin().await?;
    edit_outline(&mut tx, id).await?;
    // 잡 → 절 순서로 잠근다 — 워커의 선점과 순서가 다르면 서로 기다린다.
    sqlx::query("DELETE FROM book_jobs WHERE project_id=$1").bind(id).execute(&mut *tx).await?;
    lock_nodes(&mut tx, id).await?;
    // 노드에 붙은 표지·BGM 파일 정리(책 레벨 표지·테마는 보존, D-108 ③).
    enqueue_media_files(&mut *tx, id, None, false).await?;
    sqlx::query("DELETE FROM book_nodes WHERE project_id=$1").bind(id).execute(&mut *tx).await?;
    // 공개 범위가 정해져 있었으면 0 으로 — 새로 쓴 절이 옛 범위로 열리지 않게 (D-331). 제한 없음은 그대로 둔다.
    sqlx::query("UPDATE book_projects SET status='planning', paused=false, published_upto=CASE WHEN published_upto IS NOT NULL THEN 0 END WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_form_empty_counts_parse_as_none() {
        // 장수·절수를 비우면(자동) 브라우저가 빈 값으로 보낸다 — 과거엔 Option<i64>가 ""에서
        // 파싱 실패해 폼 전체가 깨져 "디폴트로 생성 불가"였다. 이제 빈 값은 None으로.
        let f: OutlineGenForm =
            serde_urlencoded::from_str("chapters=&sections_per=&chars_per=2000").unwrap();
        assert_eq!(f.chapters, None);
        assert_eq!(f.sections_per, None);
        assert_eq!(f.chars_per, Some(2000));
        // 숫자를 넣으면 그대로 파싱.
        let g: OutlineGenForm =
            serde_urlencoded::from_str("chapters=3&sections_per=2&chars_per=1500").unwrap();
        assert_eq!((g.chapters, g.sections_per, g.chars_per), (Some(3), Some(2), Some(1500)));
        // 필드 자체가 없어도 OK(기본 None).
        let h: OutlineGenForm = serde_urlencoded::from_str("chars_per=2000").unwrap();
        assert_eq!((h.chapters, h.sections_per), (None, None));
    }
}
