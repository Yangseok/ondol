use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::handlers::{page_context, render};
use crate::error::Result;
use crate::AppState;
use super::*;

// ── /studio/{id}/outline — 목차 ───────────────────────────────────
#[derive(Serialize, sqlx::FromRow, Clone)]
struct NodeRow {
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
struct VolumeGroup {
    part: Option<NodeRow>,
    groups: Vec<ChapterGroup>,
}


#[derive(Deserialize)]
pub struct OutlineQuery {
    #[serde(default)]
    pub err: Option<String>,
    /// write_start 직후 안내 배너용("이 장 집필"/"이어가기"를 눌러 큐에 적재했음).
    #[serde(default)]
    pub started: Option<i64>,
}

pub async fn outline(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    axum::extract::Query(q): axum::extract::Query<OutlineQuery>,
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
    // 목차 생성 실패 사유를 사람이 읽을 수 있는 안내로 (카탈로그 키 → 현재 UI 언어; D-093 후속).
    let err_key = q.err.as_deref().and_then(|e| match e {
        "ai" => Some("st.banner.err_ai"),
        "gen" => Some("st.banner.err_gen"),
        "parse" => Some("st.banner.err_parse"),
        "busy" => Some("st.banner.err_busy"),
        "crit_empty" => Some("st.banner.crit_empty"),
        "media_type" => Some("st.banner.media_type"),
        "media_size" => Some("st.banner.media_size"),
        _ => None,
    });
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let err_msg = err_key.map(|k| crate::i18n::translate(&ui, k));
    let mut nodes = sqlx::query_as::<_, NodeRow>(
        "SELECT id, parent_id, order_index, depth, kind, title, brief, status, char_count, target_chars, review_reason
         FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    // needs_review 사유를 표시 언어로(D-105). 다른 상태의 잔여 사유는 노출하지 않는다.
    for n in &mut nodes {
        if n.status == "needs_review" && !n.review_reason.is_empty() {
            n.review_reason = crate::i18n::humanize(&ui, &n.review_reason);
        } else {
            n.review_reason.clear();
        }
    }
    // 권›장›절 3단 묶음(D-108) — 규칙은 순수 함수(group_outline), 여기선 행 매핑만.
    let kinds: Vec<crate::book::NodeKind> =
        nodes.iter().map(|n| crate::book::NodeKind::from_str(&n.kind)).collect();
    let volumes: Vec<VolumeGroup> = crate::book::group_outline(&kinds)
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
        .collect();
    // 진행 스트립 초기값(D-106) — 이후 갱신은 WS/폴링이 담당.
    let strip_total = nodes.iter().filter(|n| n.kind == "section").count() as i64;
    let strip_done = nodes
        .iter()
        .filter(|n| {
            n.kind == "section" && matches!(n.status.as_str(), "drafted" | "approved" | "reviewed")
        })
        .count() as i64;
    let strip_current = nodes
        .iter()
        .find(|n| n.kind == "section" && (n.status == "generating" || n.status == "reviewing"))
        .cloned();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("nodes", &nodes);
    ctx.insert("volumes", &volumes);
    ctx.insert("strip_total", &strip_total);
    ctx.insert("strip_done", &strip_done);
    ctx.insert("strip_current", &strip_current);
    // 장별 최신 비평(D-107) — 장 푸터에 표시, "지적된 절만 퇴고" 버튼의 근거.
    ctx.insert("critiques", &super::latest_critiques(&state, id).await?);
    // 표지·BGM(D-108 ③) — 권/장/절 ⚙ 설정의 현재 첨부 표시용.
    ctx.insert("media", &super::media_map(&state, id).await?);
    ctx.insert("err_msg", &err_msg);
    ctx.insert("err_kind", &q.err);
    ctx.insert("started", &q.started);
    ctx.insert("studio_screen", "outline");
    Ok(render(&state, "studio/outline.html", &ctx)?.into_response())
}

#[derive(sqlx::FromRow, Serialize)]
struct NodeStatus {
    id: i64,
    status: String,
    char_count: i64,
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
    let Some(user) = gate(&state, &session).await? else {
        return Ok(axum::Json(Vec::<NodeStatus>::new()).into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(axum::Json(Vec::<NodeStatus>::new()).into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(axum::Json(Vec::<NodeStatus>::new()).into_response());
    }
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let rows: Vec<(i64, String, i64, String)> = sqlx::query_as(
        "SELECT id, status, char_count, review_reason FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let rows: Vec<NodeStatus> = rows
        .into_iter()
        .map(|(nid, status, char_count, reason)| {
            let review_reason = (status == "needs_review" && !reason.is_empty())
                .then(|| crate::i18n::humanize(&ui, &reason));
            NodeStatus { id: nid, status, char_count, review_reason }
        })
        .collect();
    Ok(axum::Json(rows).into_response())
}

async fn node_status_snapshot(state: &AppState, id: i64) -> Vec<NodeStatus> {
    sqlx::query_as::<_, (i64, String, i64)>(
        "SELECT id, status, char_count FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(nid, status, char_count)| NodeStatus { id: nid, status, char_count, review_reason: None })
    .collect()
}

/// GET .../outline/ws — 집필 진행 실시간 푸시(WebSocket, D-070).
/// 연결 즉시 현재 스냅샷(배열)을 보낸 뒤, 워커가 발신하는 절 상태 변화를 객체로 스트리밍한다.
/// 폴링(`/outline/status`)은 폴백으로 유지 — WS 실패/종료 시 프런트가 자동 전환.
pub async fn outline_ws(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    ws: axum::extract::ws::WebSocketUpgrade,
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

#[derive(serde::Deserialize)]
struct OutlineJson {
    #[serde(default)]
    chapters: Vec<OutlineChapter>,
}
#[derive(serde::Deserialize)]
struct OutlineChapter {
    #[serde(default)]
    title: String,
    #[serde(default)]
    sections: Vec<OutlineSection>,
}
#[derive(serde::Deserialize)]
struct OutlineSection {
    #[serde(default)]
    title: String,
    #[serde(default)]
    brief: String,
}

/// 객체에서 후보 키들 중 첫 비어있지 않은 문자열을 꺼낸다.
fn json_str(o: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = o.get(*k).and_then(|x| x.as_str()) {
            if !s.trim().is_empty() {
                return s.trim().to_string();
            }
        }
    }
    String::new()
}
/// 객체에서 후보 키들 중 첫 배열을 꺼낸다.
fn json_arr<'a>(
    o: &'a serde_json::Map<String, serde_json::Value>,
    keys: &[&str],
) -> Option<&'a Vec<serde_json::Value>> {
    keys.iter().find_map(|k| o.get(*k).and_then(|x| x.as_array()))
}

/// 목차 응답을 관대하게 파싱한다(D-070): 추론형/타 모델이 우리 스키마를 안 지켜도 복구.
/// ① 먼저 엄격 파싱(로컬에서 잘 되던 정상 출력은 그대로 통과 — 회귀 없음).
/// ② 실패 시 변형 키(structure/parts, sections/chapters, brief/summary 등)를 매핑.
fn parse_outline(text: &str) -> Option<OutlineJson> {
    let js = extract_json(text);
    // ① 엄격 — 정상 스키마면 즉시 채택.
    if let Ok(p) = serde_json::from_str::<OutlineJson>(js) {
        if !p.chapters.is_empty() {
            return Some(p);
        }
    }
    // ② 관대 — Value로 받아 변형 스키마를 흡수.
    let v: serde_json::Value = serde_json::from_str(js).ok()?;
    // 최상위 장 배열: 객체면 후보 키, 배열이면 그대로.
    let top: Vec<serde_json::Value> = if let Some(arr) = v.as_array() {
        arr.clone()
    } else {
        // 객체가 아니면(스칼라) None — v.as_object()?가 그 역할까지 겸한다
        json_arr(v.as_object()?, &["chapters", "structure", "parts", "outline", "toc", "목차"])?.clone()
    };
    let sec_keys = ["sections", "chapters", "subsections", "items", "절"];
    let title_keys = ["title", "name", "heading", "제목"];
    let brief_keys = ["brief", "summary", "description", "content", "desc", "요약"];
    let mut chapters: Vec<OutlineChapter> = Vec::new();
    let mut loose: Vec<OutlineSection> = Vec::new(); // 하위 배열 없는 잎 요소(평면 목록 대비)
    for el in &top {
        let Some(o) = el.as_object() else { continue };
        let title = json_str(o, &title_keys);
        if let Some(subs) = json_arr(o, &sec_keys) {
            let sections: Vec<OutlineSection> = subs
                .iter()
                .filter_map(|s| s.as_object())
                .map(|so| OutlineSection { title: json_str(so, &title_keys), brief: json_str(so, &brief_keys) })
                .filter(|s| !s.title.is_empty())
                .collect();
            if !sections.is_empty() {
                chapters.push(OutlineChapter { title, sections });
            }
        } else if !title.is_empty() {
            // 장 없이 절만 평면 나열된 경우 → 한 장으로 모음.
            loose.push(OutlineSection { title, brief: json_str(o, &brief_keys) });
        }
    }
    if !loose.is_empty() {
        chapters.push(OutlineChapter { title: "본문".into(), sections: loose });
    }
    if chapters.is_empty() {
        None
    } else {
        Some(OutlineJson { chapters })
    }
}

/// 빈 문자열("")을 None으로 역직렬화. HTML number 입력을 비우면 브라우저가 `name=`(빈 값)으로
/// 보내는데, `Option<i64>`는 ""를 i64로 파싱하려다 **폼 전체가 실패**한다(장수·절수 비운 자동
/// 목차 생성이 안 되던 원인). 비었으면 None, 값이 있으면 파싱.
fn empty_string_as_none<'de, D>(d: D) -> std::result::Result<Option<i64>, D::Error>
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
}

/// 장 C개를 권 P개로 균등 분할할 때 **각 권이 시작하는 장 인덱스**(0-기반, 첫 권 포함).
/// P<=1이거나 장이 없으면 빈 목록(권 없음). 나머지는 앞 권부터 1장씩 더 받는다.
fn part_boundaries(chapter_count: usize, parts: i64) -> Vec<usize> {
    if parts <= 1 || chapter_count == 0 {
        return Vec::new();
    }
    let p = (parts as usize).min(chapter_count);
    (0..p).map(|i| i * chapter_count / p).collect()
}

pub async fn outline_generate(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<OutlineGenForm>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio"));
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio"));
    }
    let Some(preset) = studio_preset_opt(&state, "planner").await else {
        return Ok(Redirect::to(&format!("/studio/{id}/outline?err=ai")));
    };
    let writer = crate::ai::writer_from_preset(&preset, &state.http, state.config.ai_timeout());
    // 절당 글자수(기본 2000) → 절 수·장 수 제약 문구를 동적으로 구성.
    let chars_per = form.chars_per.filter(|n| *n > 0).unwrap_or(2000).clamp(300, 20000);
    let ch_opt = form.chapters.filter(|n| *n > 0).map(|n| n.min(100));
    let sp_opt = form.sections_per.filter(|n| *n > 0).map(|n| n.min(30));
    let constraint = match (ch_opt, sp_opt) {
        (Some(c), Some(s)) => {
            format!("반드시 정확히 {c}개의 '장', 그리고 각 장마다 반드시 정확히 {s}개의 '절'(총 {}개 절)", c * s)
        }
        (Some(c), None) => {
            let total = (project.target_chars / chars_per).max(c).min(300);
            format!("반드시 정확히 {c}개의 '장'(절은 각 장에 적절히 배분, 총 약 {total}개 절)")
        }
        (None, Some(s)) => {
            let total = (project.target_chars / chars_per).max(s).min(300);
            let chs = (total / s).max(1);
            format!("각 장마다 반드시 정확히 {s}개의 '절'(약 {chs}개 장)")
        }
        (None, None) => {
            let total = (project.target_chars / chars_per).clamp(2, 200);
            format!("약 {total}개의 '절'")
        }
    };
    // 개수를 명시한 경우, 스키마 뒤에 '절대 조건'으로 한 번 더 못박아 모델 준수율을 높인다.
    let count_emphasis = match (ch_opt, sp_opt) {
        (Some(c), Some(s)) => format!(
            "\n\n[개수 엄수 — 절대 조건] chapters 배열 길이는 정확히 {c}, 각 chapter의 sections 배열 길이는 정확히 {s}여야 합니다. 어떤 경우에도 이보다 많거나 적게 만들지 말고, 이야기를 이 개수 안에서 완결되게 배분하세요."
        ),
        (Some(c), None) => format!(
            "\n\n[개수 엄수 — 절대 조건] chapters 배열 길이는 정확히 {c}여야 합니다. 어떤 경우에도 이보다 많거나 적게 만들지 말고, 이야기를 {c}개 장 안에서 완결되게 배분하세요."
        ),
        (None, Some(s)) => format!(
            "\n\n[개수 엄수 — 절대 조건] 각 chapter의 sections 배열 길이는 정확히 {s}여야 합니다. 어떤 경우에도 이보다 많거나 적게 만들지 마세요."
        ),
        (None, None) => String::new(),
    };
    let system = "당신은 전문 편집자입니다. 주어진 기획으로 책의 목차(장/절)를 설계합니다. \
                  지정된 장·절 개수는 반드시 정확히 지켜야 하는 절대 조건입니다(더도 덜도 안 됨 — \
                  배열 길이를 지정된 수와 정확히 일치시키세요). 반드시 JSON만 출력하세요(설명·코드펜스 금지)."
        .to_string();
    let system = crate::book::with_lang(system, &project.writing_lang); // D-094: 목차도 산출물 언어로
    let kind_label = if project.kind == "nonfiction" { "논픽션" } else { "소설" };
    // 작품 바이블의 플롯 비트를 구조 가이드로 주입(§1).
    let beats: Vec<(String, String)> = sqlx::query_as(
        "SELECT label, description FROM book_plot_beats WHERE project_id=$1 ORDER BY order_index, id",
    ).bind(id).fetch_all(&state.pool).await?;
    let beats_block = if beats.is_empty() {
        String::new()
    } else {
        let mut s = String::from("\n[플롯 구조(이 단계 흐름을 따르도록 장을 배치)]\n");
        for (l, d) in &beats {
            s.push_str(&format!("- {}{}\n", l.trim(), if d.trim().is_empty() { String::new() } else { format!(": {}", d.trim()) }));
        }
        s
    };
    let prompt = format!(
        "[기획]\n제목: {}\n종류: {}\n장르: {}\n로그라인: {}\n톤: {}\n시놉시스:\n{}\n{}\n\
         {}로 구성된 목차를 아래 JSON 스키마로 작성:\n\
         {{\"chapters\":[{{\"title\":\"장 제목\",\"sections\":[{{\"title\":\"절 제목\",\"brief\":\"이 절에서 다룰 핵심 1~2문장\"}}]}}]}}{}",
        project.title, kind_label, project.genre, project.logline, project.tone, project.synopsis, beats_block, constraint, count_emphasis
    );
    // 구조화 출력(JSON 스키마 강제) — 추론형 등 모델이 임의 스키마로 답하는 것을 막는다.
    // 백엔드가 미지원이면 ai 계층이 일반 호출로 폴백(로컬 호환 보존).
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "chapters": {"type": "array", "items": {
                "type": "object",
                "properties": {
                    "title": {"type": "string"},
                    "sections": {"type": "array", "items": {
                        "type": "object",
                        "properties": {"title": {"type": "string"}, "brief": {"type": "string"}},
                        "required": ["title", "brief"]
                    }}
                },
                "required": ["title", "sections"]
            }}
        },
        "required": ["chapters"]
    });
    let text = match writer
        .generate_json(&system, &prompt, preset.max_tokens(), schema)
        .await
    {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!("[studio] 목차 생성 실패(project {id}): {e}");
            return Ok(Redirect::to(&format!("/studio/{id}/outline?err=gen")));
        }
    };
    // 관대한 파싱(엄격 우선 → 변형 스키마 흡수) — 로컬에서 잘 되던 출력은 그대로 통과.
    let parsed: OutlineJson = match parse_outline(&text) {
        Some(p) => p,
        None => {
            tracing::warn!("[studio] 목차 JSON 파싱 실패(project {id}): {}", text.chars().take(200).collect::<String>());
            return Ok(Redirect::to(&format!("/studio/{id}/outline?err=parse")));
        }
    };
    // 절당 목표 글자수는 사용자가 지정한 chars_per를 그대로 사용.
    let per = chars_per;

    // 기존 목차 교체
    sqlx::query("DELETE FROM book_nodes WHERE project_id=$1").bind(id).execute(&state.pool).await?;
    // 권 구분자(D-108): 지정 권 수만큼 장을 균등 분할해 시작 지점에 꽂는다.
    // 제목은 산출물 언어(D-094)로 "{n}권"류 기본값 — 이후 목차에서 자유 수정.
    let boundaries = part_boundaries(parsed.chapters.len(), form.parts.unwrap_or(0));
    let mut part_no = 0usize;
    let mut oi = 0i64;
    for (ci, ch) in parsed.chapters.into_iter().enumerate() {
        if boundaries.contains(&ci) {
            part_no += 1;
            let ptitle = crate::i18n::translate(&project.writing_lang, "st.part_default_n")
                .replace("{n}", &part_no.to_string());
            sqlx::query(
                "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title)
                 VALUES ($1, NULL, $2, 0, 'part', $3)",
            )
            .bind(id)
            .bind(oi)
            .bind(ptitle)
            .execute(&state.pool)
            .await?;
            oi += 1;
        }
        let chap_id: i64 = sqlx::query_scalar(
            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title)
             VALUES ($1, NULL, $2, 0, 'chapter', $3) RETURNING id",
        )
        .bind(id)
        .bind(oi)
        .bind(ch.title.trim())
        .fetch_one(&state.pool)
        .await?;
        oi += 1;
        for se in ch.sections {
            sqlx::query(
                "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, brief, target_chars, status)
                 VALUES ($1,$2,$3,1,'section',$4,$5,$6,'pending')",
            )
            .bind(id)
            .bind(chap_id)
            .bind(oi)
            .bind(se.title.trim())
            .bind(se.brief.trim())
            .bind(per)
            .execute(&state.pool)
            .await?;
            oi += 1;
        }
    }
    sqlx::query("UPDATE book_projects SET status='outlined' WHERE id=$1 AND status='planning'")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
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
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    Form(form): Form<NodeEdit>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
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
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

pub async fn outline_clear(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 안전장치: 집필/퇴고 진행 중이면 삭제 거부.
                if project_busy(&state, id).await? {
                    return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
                }
                sqlx::query("DELETE FROM book_jobs WHERE project_id=$1").bind(id).execute(&state.pool).await?;
                // 노드에 붙은 표지·BGM 파일 정리(책 레벨 표지·테마는 보존, D-108 ③).
                enqueue_media_files(&state.pool, id, None, false).await?;
                sqlx::query("DELETE FROM book_nodes WHERE project_id=$1").bind(id).execute(&state.pool).await?;
                sqlx::query("UPDATE book_projects SET status='planning', paused=false WHERE id=$1")
                    .bind(id)
                    .execute(&state.pool)
                    .await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_json_strips_code_fence() {
        assert_eq!(extract_json("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(extract_json("```\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(extract_json("  {\"a\":1}  "), "{\"a\":1}");
    }

    #[test]
    fn part_boundaries_split_chapters_evenly() {
        // 장 10개를 3권으로: 앞 권부터 4·3·3 — 시작 인덱스 0,4,7... (i*C/P: 0,3,6)
        assert_eq!(part_boundaries(10, 3), vec![0, 3, 6]);
        // 정확히 나누어떨어지면 균등.
        assert_eq!(part_boundaries(6, 2), vec![0, 3]);
        // 권 수 ≥ 장 수면 장마다 한 권씩(중복 시작 없음).
        assert_eq!(part_boundaries(2, 5), vec![0, 1]);
        // 1권 이하·빈 목차는 구분자 없음.
        assert!(part_boundaries(10, 1).is_empty());
        assert!(part_boundaries(0, 3).is_empty());
    }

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

    #[test]
    fn parse_outline_json_shape() {
        let j = r#"{"chapters":[{"title":"1장","sections":[{"title":"1절","brief":"핵심"},{"title":"2절"}]}]}"#;
        let p: OutlineJson = serde_json::from_str(j).unwrap();
        assert_eq!(p.chapters.len(), 1);
        assert_eq!(p.chapters[0].sections.len(), 2);
        assert_eq!(p.chapters[0].sections[0].brief, "핵심");
        assert_eq!(p.chapters[0].sections[1].brief, ""); // brief 누락도 허용
    }

    #[test]
    fn parse_outline_tolerant() {
        // ① 정상 스키마(로컬에서 잘 되던 출력) — 그대로 통과(회귀 없음). 코드펜스도 허용.
        let ok = "```json\n{\"chapters\":[{\"title\":\"1장\",\"sections\":[{\"title\":\"1절\",\"brief\":\"핵심\"}]}]}\n```";
        let p = parse_outline(ok).expect("정상 스키마");
        assert_eq!(p.chapters.len(), 1);
        assert_eq!(p.chapters[0].sections[0].brief, "핵심");

        // ② 추론형 모델 변형 스키마(structure/part/chapter_number/summary) — 흡수해야.
        let weird = r#"{"title":"테스트","structure":[
            {"part":1,"title":"1부","chapters":[
                {"chapter_number":1,"title":"파도","summary":"도착"},
                {"chapter_number":2,"title":"숲","summary":"탐험"}
            ]},
            {"part":2,"title":"2부","chapters":[
                {"chapter_number":3,"title":"유적","summary":"발견"}
            ]}
        ]}"#;
        let p = parse_outline(weird).expect("변형 스키마 복구");
        assert_eq!(p.chapters.len(), 2, "part→chapter 매핑");
        assert_eq!(p.chapters[0].title, "1부");
        assert_eq!(p.chapters[0].sections.len(), 2, "chapters→sections 매핑");
        assert_eq!(p.chapters[0].sections[0].title, "파도");
        assert_eq!(p.chapters[0].sections[0].brief, "도착", "summary→brief 매핑");

        // ③ 도저히 못 읽으면 None.
        assert!(parse_outline("그냥 산문 텍스트, JSON 아님").is_none());
    }
}
