//! 장 비평 → 절 정밀 퇴고 (D-107).
//!
//! 흐름: ① "이 장 비평" — 장 전문 + 설정(캐논·인물·복선)을 편집자 페르소나에 주고
//! **문제 있는 절만** 구조화(JSON)로 지목받아 저장 ② 사용자가 검토 ③ "지적된 절만 퇴고" —
//! 각 절에 **자기 지적사항만** directive로 넣어 기존 퇴고 파이프라인 실행(멀쩡한 절 불변).
//! 장 전체 소견(문체 등)은 별도 버튼으로 장 단위 퇴고에 태운다.
//! 비평가는 `studio_critic` 역할 프리셋(미배정 시 studio 폴백) — 집필 모델과 다른 모델을
//! 배정하면 "다른 시선"의 검토가 된다(같은 모델의 자기 퇴고는 자기 습관에 관대하다).

use axum::extract::{Path, State};
use axum::response::Redirect;
use axum::Form;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::AppState;
use super::*;

/// 저장·표시용 지적 항목 — 비평 시점에 절 번호를 node_id로 굳혀 둔다
/// (이후 목차가 재정렬돼도 지적이 엉뚱한 절에 붙지 않게).
#[derive(Serialize, Deserialize, Clone)]
pub struct FindingView {
    pub node_id: i64,
    pub title: String,
    pub issue: String,
    pub suggestion: String,
}

#[derive(Serialize)]
pub(super) struct CritiqueView {
    pub id: i64,
    pub chapter_id: i64,
    pub overall: String,
    pub findings: Vec<FindingView>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// 장별 최신 비평 1건씩 — outline 화면 표시용(키: chapter_id 문자열).
pub(super) async fn latest_critiques(
    state: &AppState,
    project_id: i64,
) -> Result<std::collections::HashMap<String, CritiqueView>> {
    let rows: Vec<(i64, i64, String, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT DISTINCT ON (chapter_id) id, chapter_id, overall, findings, created_at
         FROM book_critiques WHERE project_id=$1 ORDER BY chapter_id, id DESC",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, chapter_id, overall, findings, created_at)| {
            let findings: Vec<FindingView> = serde_json::from_str(&findings).unwrap_or_default();
            (chapter_id.to_string(), CritiqueView { id, chapter_id, overall, findings, created_at })
        })
        .collect())
}

#[derive(Deserialize)]
pub struct CritiqueForm {
    #[serde(default)]
    pub chapter: i64,
}

/// 비평 답의 출력 상한이 이보다 작으면 올려 보낸다 — 잘리면 JSON 을 읽을 수 없다.
pub(super) const CRITIQUE_MIN_TOKENS: u32 = 1500;

/// 장 제목과 본문 있는 절(서사 순서) — 비평 대상은 쓰인 글이다. 이 책의 장이 아니면 `None`.
pub(super) async fn critique_sections(
    pool: &sqlx::PgPool,
    project_id: i64,
    chapter: i64,
) -> Result<Option<(String, Vec<(i64, String, String)>)>> {
    let title: Option<String> =
        sqlx::query_scalar("SELECT title FROM book_nodes WHERE id=$1 AND project_id=$2 AND kind='chapter'")
            .bind(chapter)
            .bind(project_id)
            .fetch_optional(pool)
            .await?;
    let Some(title) = title else { return Ok(None) };
    let sections = sqlx::query_as(
        "SELECT id, title, content FROM book_nodes
         WHERE parent_id=$1 AND kind='section' AND content <> '' ORDER BY order_index",
    )
    .bind(chapter)
    .fetch_all(pool)
    .await?;
    Ok(Some((title, sections)))
}

/// 비평 요청 — 실행 전 예상도 이 글로 셈한다 (D-327).
pub(super) fn critique_request(
    bible: &crate::book::PromptBible,
    chapter_title: &str,
    sections: &[(i64, String, String)],
    writing_lang: &str,
) -> (String, String) {
    let numbered: Vec<(String, String)> = sections.iter().map(|(_, t, c)| (t.clone(), c.clone())).collect();
    let (system, prompt) =
        crate::book::build_critique_prompt(chapter_title, &numbered, bible.canon(), &bible.character_notes(), &bible.open_threads());
    (crate::book::with_lang(system, writing_lang), prompt) // D-094: 산출물 언어
}

/// POST /studio/{id}/critique — 이 장 비평 실행(동기 LLM 호출, 리포트와 동형).
pub async fn critique_run(
    State(state): State<AppState>,
    StudioProject { user, project }: StudioProject,
    Form(form): Form<CritiqueForm>,
) -> Result<Redirect> {
    let id = project.id;
    let outline_url = format!("/studio/{id}/outline");
    let Some((chapter_title, sections)) = critique_sections(&state.pool, id, form.chapter).await? else {
        return Ok(Redirect::to(&outline_url));
    };
    if sections.is_empty() {
        return Ok(Redirect::to(&format!("{outline_url}?err=crit_empty")));
    }
    let Some(preset) = studio_preset_opt(&state, "critic").await else {
        return Ok(Redirect::to(&format!("{outline_url}?err=ai")));
    };
    let critic = studio_writer(&state, &preset, user.id); // D-149: 사용자 일일 예산

    // 설정 자료를 읽기 **전** 의 숨김 순번을 비평에 적는다 — 그 뒤에 커밋된 숨김은 순번이 더 크므로
    // 이 비평은 "숨기기 전에 받은 것"이 되어 퇴고 지시로 쓰이지 않는다 (D-324). 시각으로 견주면 안 된다:
    // 숨김이 때를 찍고 커밋하기 전에 여기서 설정을 읽으면 비평의 시각이 더 늦다.
    let hidden_seq: i64 = sqlx::query_scalar("SELECT ai_hidden_seq FROM book_projects WHERE id=$1")
        .bind(id)
        .fetch_one(&state.pool)
        .await?;
    let bible = crate::book::PromptBible::load(&state.pool, id).await?;
    let (system, prompt) = critique_request(&bible, &chapter_title, &sections, &project.writing_lang);
    // 구조화 출력으로 스키마 강제(후처리와 동형) — 미지원 백엔드는 일반 호출 폴백.
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "overall": {"type": "string"},
            "sections": {"type": "array", "items": {"type": "object", "properties": {
                "no": {"type": "integer"}, "issue": {"type": "string"}, "suggestion": {"type": "string"}
            }, "required": ["no", "issue"]}}
        },
        "required": ["sections"]
    });
    let raw = match critic.generate_json(&system, &prompt, preset.max_tokens().max(CRITIQUE_MIN_TOKENS), schema).await {
        Ok(t) => t,
        // 예산 소진은 모델 장애가 아니다 — 별도 안내로 구분한다 (D-149).
        Err(e) if crate::ai::is_quota_exceeded(&e) => {
            return Ok(Redirect::to(&format!("{outline_url}?err=quota")));
        }
        Err(e) => {
            tracing::warn!("장 비평 호출 실패(project {id}, chapter {}): {e}", form.chapter);
            return Ok(Redirect::to(&format!("{outline_url}?err=gen")));
        }
    };
    let critique = crate::book::parse_critique(&raw);
    // 절 번호 → node_id 매핑(범위 밖 번호는 모델 환각 — 버린다).
    let findings: Vec<FindingView> = critique
        .findings
        .into_iter()
        .filter_map(|f| {
            sections.get(f.no - 1).map(|(nid, title, _)| FindingView {
                node_id: *nid,
                title: title.clone(),
                issue: f.issue,
                suggestion: f.suggestion,
            })
        })
        .collect();
    sqlx::query(
        "INSERT INTO book_critiques (project_id, chapter_id, overall, findings, hidden_seq) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(id)
    .bind(form.chapter)
    .bind(critique.overall.trim())
    .bind(serde_json::to_string(&findings).unwrap_or_else(|_| "[]".into()))
    .bind(hidden_seq)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to(&outline_url))
}

#[derive(Deserialize)]
pub struct CritiqueApplyForm {
    /// "flagged"(기본) = 지적된 절만 각자 지시문으로, "chapter" = 장 전체에 overall 지시문.
    #[serde(default)]
    pub scope: String,
}

/// 퇴고 지시로 바꿀 비평 하나.
pub(super) struct Critique {
    chapter_id: i64,
    overall: String,
    findings: Vec<FindingView>,
    /// 비평을 받기 전의 숨김 순번.
    seq: i64,
    /// 비평을 받은 뒤에 작가가 무언가를 숨겼다.
    outdated: bool,
}

/// 비평에서 나올 퇴고 — 실행 전 예상과 적용이 함께 쓴다 (D-327).
pub(super) enum CritiqueOrders {
    /// 장의 완료된 절 모두에 같은 지시문.
    Chapter(i64, String),
    /// 절마다 자기 지적만.
    Sections(Vec<(i64, String)>),
}

impl Critique {
    /// 이 책의 비평이 아니면 `None`.
    pub(super) async fn load(pool: &sqlx::PgPool, project_id: i64, id: i64) -> Result<Option<Self>> {
        let row: Option<(i64, String, String, i64, bool)> = sqlx::query_as(
            "SELECT c.chapter_id, c.overall, c.findings, c.hidden_seq, c.hidden_seq < p.ai_hidden_seq
               FROM book_critiques c JOIN book_projects p ON p.id = c.project_id
              WHERE c.id=$1 AND c.project_id=$2",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(pool)
        .await?;
        Ok(row.map(|(chapter_id, overall, findings, seq, outdated)| Self {
            chapter_id,
            overall: overall.trim().to_string(),
            findings: serde_json::from_str(&findings).unwrap_or_default(),
            seq,
            outdated,
        }))
    }

    /// 비평은 모델이 쓴 글이다. 작가가 그 뒤에 무언가를 숨겼다면 숨긴 내용이 비평에 남아 있을 수 있고,
    /// 퇴고 지시문으로 쓰면 그대로 모델에 다시 간다 — 숨기기 전에 받은 비평은 쓰지 않는다(`None`, D-324).
    pub(super) fn orders(&self, scope: &str) -> Option<CritiqueOrders> {
        if self.outdated {
            return None;
        }
        // 장 전체 소견 → 그 장의 완료 절 전부에 같은 지시문(문체처럼 전 절 공통 문제).
        if scope == "chapter" {
            return Some(if self.overall.is_empty() {
                CritiqueOrders::Sections(Vec::new())
            } else {
                CritiqueOrders::Chapter(self.chapter_id, self.overall.clone())
            });
        }
        // 지적된 절만 — 각 절에 자기 지적(issue+suggestion)만 지시문으로. 멀쩡한 절 불변.
        let directive = |f: &FindingView| if f.suggestion.is_empty() { f.issue.clone() } else { format!("{} — {}", f.issue, f.suggestion) };
        Some(CritiqueOrders::Sections(self.findings.iter().map(|f| (f.node_id, directive(f))).collect()))
    }
}

/// POST /studio/{id}/critique/{cid}/apply — 비평을 퇴고 지시로 전환(D-107 ③).
pub async fn critique_apply(
    State(state): State<AppState>,
    Path((id, cid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
    Form(form): Form<CritiqueApplyForm>,
) -> Result<Redirect> {
    let mut started = 0u64;
    if let Some(critique) = Critique::load(&state.pool, id, cid).await? {
        let Some(orders) = critique.orders(&form.scope) else {
            return Ok(Redirect::to(&format!("/studio/{id}/outline?err=crit_hidden")));
        };
        // 비평은 **모델 산출물** — 퇴고 프롬프트에서 최우선 지시로 승격하지 않는다 (D-158).
        // 퇴고 잡은 비평의 순번을 지닌다 — 위 확인과 아래 적재 사이에 숨겨도 워커가 집을 때 버린다.
        let seq = Some(critique.seq);
        match orders {
            CritiqueOrders::Chapter(chapter, directive) => {
                started = crate::book::enqueue_reviews_at(&state.pool, id, Some(chapter), &directive, "model", seq).await?;
            }
            CritiqueOrders::Sections(sections) => {
                for (node, directive) in sections {
                    started += crate::book::enqueue_review_one_at(&state.pool, id, node, &directive, "model", seq).await?;
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline?started={started}")))
}
