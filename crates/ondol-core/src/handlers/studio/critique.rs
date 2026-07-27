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
use tower_sessions::Session;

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

/// POST /studio/{id}/critique — 이 장 비평 실행(동기 LLM 호출, 리포트와 동형).
pub async fn critique_run(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<CritiqueForm>,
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
    let outline_url = format!("/studio/{id}/outline");
    // 장 확인 + 본문 있는 절(서사 순서) — 비평 대상은 쓰인 글이다.
    let chapter: Option<(String,)> = sqlx::query_as(
        "SELECT title FROM book_nodes WHERE id=$1 AND project_id=$2 AND kind='chapter'",
    )
    .bind(form.chapter)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((chapter_title,)) = chapter else {
        return Ok(Redirect::to(&outline_url));
    };
    let sections: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT id, title, content FROM book_nodes
         WHERE parent_id=$1 AND kind='section' AND content <> '' ORDER BY order_index",
    )
    .bind(form.chapter)
    .fetch_all(&state.pool)
    .await?;
    if sections.is_empty() {
        return Ok(Redirect::to(&format!("{outline_url}?err=crit_empty")));
    }
    let Some(preset) = studio_preset_opt(&state, "critic").await else {
        return Ok(Redirect::to(&format!("{outline_url}?err=ai")));
    };
    let critic = studio_writer(&state, &preset, user.id); // D-149: 사용자 일일 예산

    let canon: Vec<String> =
        sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 AND status='approved' ORDER BY id")
            .bind(id)
            .fetch_all(&state.pool)
            .await?;
    let characters: Vec<String> = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT name, role, personality, voice FROM book_characters WHERE project_id=$1 ORDER BY order_index, id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(|(n, r, p, v)| format!("{n}({r}) 성격:{p} 말투:{v}"))
    .collect();
    let open_threads: Vec<String> = sqlx::query_scalar(
        "SELECT label FROM book_threads WHERE project_id=$1 AND status='open' ORDER BY id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    let numbered: Vec<(String, String)> =
        sections.iter().map(|(_, t, c)| (t.clone(), c.clone())).collect();
    let (system, prompt) =
        crate::book::build_critique_prompt(&chapter_title, &numbered, &canon, &characters, &open_threads);
    let system = crate::book::with_lang(system, &project.writing_lang); // D-094: 산출물 언어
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
    let raw = match critic.generate_json(&system, &prompt, preset.max_tokens().max(1500), schema).await {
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
        "INSERT INTO book_critiques (project_id, chapter_id, overall, findings) VALUES ($1,$2,$3,$4)",
    )
    .bind(id)
    .bind(form.chapter)
    .bind(critique.overall.trim())
    .bind(serde_json::to_string(&findings).unwrap_or_else(|_| "[]".into()))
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

/// POST /studio/{id}/critique/{cid}/apply — 비평을 퇴고 지시로 전환(D-107 ③).
pub async fn critique_apply(
    State(state): State<AppState>,
    session: Session,
    Path((id, cid)): Path<(i64, i64)>,
    Form(form): Form<CritiqueApplyForm>,
) -> Result<Redirect> {
    let mut started = 0u64;
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                let row: Option<(i64, String, String)> = sqlx::query_as(
                    "SELECT chapter_id, overall, findings FROM book_critiques WHERE id=$1 AND project_id=$2",
                )
                .bind(cid)
                .bind(id)
                .fetch_optional(&state.pool)
                .await?;
                if let Some((chapter_id, overall, findings)) = row {
                    if form.scope == "chapter" {
                        // 장 전체 소견 → 그 장의 완료 절 전부에 같은 지시문(문체처럼 전 절 공통 문제).
                        if !overall.trim().is_empty() {
                            started =
                                crate::book::enqueue_reviews(&state.pool, id, Some(chapter_id), overall.trim(), "model")
                                    .await?;
                        }
                    } else {
                        // 지적된 절만 — 각 절에 자기 지적(issue+suggestion)만 지시문으로. 멀쩡한 절 불변.
                        let findings: Vec<FindingView> =
                            serde_json::from_str(&findings).unwrap_or_default();
                        for f in findings {
                            let directive = if f.suggestion.is_empty() {
                                f.issue.clone()
                            } else {
                                format!("{} — {}", f.issue, f.suggestion)
                            };
                            // 비평은 **모델 산출물** — 퇴고 프롬프트에서 최우선 지시로 승격하지 않는다 (D-158).
                            started += crate::book::enqueue_review_one(&state.pool, id, f.node_id, &directive, "model")
                                .await?;
                        }
                    }
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline?started={started}")))
}
