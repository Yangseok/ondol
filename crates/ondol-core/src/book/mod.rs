//! AI 저작 스튜디오 집필 엔진 (D-070).
//!
//! 게시판과 무관한 독립 도메인. **섹션 1개 = 생성 1회**를 백그라운드 워커가 순차 처리한다.
//! 컨텍스트는 원문이 아니라 **캐논(불변 원문) + 롤링 요약 + 직전 꼬리 + brief**로 조립해
//! 책이 길어도 입력 토큰을 일정하게 유지한다(일관성 §3.5/§6).
//!
//! 서브모듈(갓 파일 분해): [`worker`](잡 큐 처리·품질 게이트·RAG) /
//! [`prompts`](프롬프트 조립·응답 파싱, 순수 함수) / [`compile`](발행용 컴파일).
//! 공용(예산·잡 적재·프리셋 해석)은 이 mod에 두고, 기존 `book::*` 경로는 재노출로 유지한다.

mod compile;
mod outline_gen;
mod outline_ops;
mod prompts;
mod worker;

pub use compile::{
    compile_board_html, compile_chapter_markdown, compile_chapters, compile_markdown, content_html,
};
pub use outline_gen::{extract_json, generate_outline, OutlineGenParams};
#[allow(deprecated)] // readable_sections 는 폐기 유예 중 (D-149)
pub use outline_ops::{
    first_changed_pos, first_changed_section_pos, group_outline, is_publishable_status, plan_move,
    readable_for_viewer, readable_sections, reset_plan, GroupedChapter, GroupedVolume, NodeKind,
    OutlineItem, ReaderSection, ResetPlan,
};
pub use prompts::{
    build_critique_prompt, build_plan_prompt, build_postprocess_prompt, build_report_prompt,
    build_review_prompt, build_review_prompt_minimal, build_section_prompt, build_suggest_prompt,
    lang_directive, parse_critique, parse_postprocess, render_report_html, with_lang, Critique,
    CritiqueFinding, PostProcess, ReviewInput, SectionInput, SuggestCtx,
};
pub use worker::process_queue;

use crate::AppState;

/// 진행 이벤트가 인스턴스 경계를 넘는 LISTEN/NOTIFY 채널 (D-181).
pub const PROGRESS_CHANNEL: &str = "ondol_book_progress";

/// 집필 진행 이벤트 — 연결된 outline 화면에 WebSocket으로 푸시한다(D-070).
/// 단일 프로젝트의 한 절 상태 변화(대기→생성 중→완료/검토필요)를 나타낸다.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct ProgressEvent {
    pub project_id: i64,
    pub node_id: i64,
    pub status: String,
    pub char_count: i64,
}

/// 프로젝트 소유자 앞으로 AI 호출을 계량하는 writer (D-149).
///
/// 잡을 처리하는 것은 워커지만 **비용을 유발한 사람은 프로젝트 소유자**다 —
/// 집필 1회 지시가 절마다 최대 4회 LLM 호출로 퍼지므로, 계량은 호출 단위로 한다.
/// 소유자가 없는 프로젝트(탈퇴로 `created_by`가 NULL)는 청구 대상이 없어 그대로 둔다.
pub(crate) async fn owner_metered(
    state: &AppState,
    project_id: i64,
    writer: std::sync::Arc<dyn crate::ai::AiWriter>,
) -> std::sync::Arc<dyn crate::ai::AiWriter> {
    let owner: Option<i64> =
        sqlx::query_scalar("SELECT created_by FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    crate::ai::metered(writer, &state.pool, owner, state.config.ai_daily_limit)
}

/// 토큰(=대략 글자) 예산 — 모델 컨텍스트 크기에 맞춰 자동 분배(§7).
/// 작은 컨텍스트 모델에서 요약·RAG·캐논이 입력을 넘치지 않게 한다("8K도 책 한 권").
/// 단위는 글자 수(join_budget·캐논 상한이 글자 기준). 설계 §7 표(8K/32K/128K)를 구간 근사.
pub struct Budget {
    pub summary_budget: usize,
    pub rag_k: usize,
    pub canon_cap: usize,
    pub output: i64,
}
pub fn budget_for(context_window: i64) -> Budget {
    if context_window < 16_000 {
        Budget { summary_budget: 1_500, rag_k: 2, canon_cap: 1_000, output: 3_000 }
    } else if context_window < 64_000 {
        Budget { summary_budget: 8_000, rag_k: 4, canon_cap: 3_000, output: 4_000 }
    } else {
        Budget { summary_budget: 24_000, rag_k: 8, canon_cap: 8_000, output: 6_000 }
    }
}

/// 캐논(불변 설정) 줄들을 글자 상한 내로 자른다(cap=0이면 무제한). 캐논은 절대 설정이라
/// 넘칠 때 마지막에 보존되지만, 상한을 둬 작은 컨텍스트에서 입력 폭주를 막는다(§7).
fn canon_capped(canon: &[String], cap: usize) -> Vec<&str> {
    if cap == 0 {
        return canon.iter().map(|s| s.as_str()).collect();
    }
    let mut out = Vec::new();
    let mut used = 0usize;
    for c in canon {
        let n = c.trim().chars().count();
        if !out.is_empty() && used + n > cap {
            break;
        }
        used += n;
        out.push(c.as_str());
    }
    out
}

/// 집필 시작 — 아직 안 쓴(또는 stale) 섹션을 잡큐에 적재하고 프로젝트를 writing으로.
/// `chapter_id`가 Some이면 그 장의 절만(장 단위 집필), None이면 전체.
///
/// **큐 재구성(D-106)**: 범위 안의 기존 *대기* 집필 잡을 비우고 현재 목차 기준으로 새로
/// 적재한다 — 큐는 항상 "지금 목차"의 거울이고, 반환값(적재 건수)은 실제 남은 절 수가
/// 된다. (예전 방식은 누를 때마다 잡이 누적돼, 재적재 절이 큐 꼬리로 밀리고 안내 숫자도
/// "새로 추가된 수"라는 오해를 낳았다.) 실행 중(running) 잡은 건드리지 않고 중복만 방지.
pub async fn enqueue_sections(
    pool: &sqlx::PgPool,
    project_id: i64,
    chapter_id: Option<i64>,
) -> Result<u64, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        r#"DELETE FROM book_jobs j USING book_nodes n
           WHERE j.node_id = n.id AND j.project_id = $1
             AND j.kind = 'section' AND j.status = 'pending'
             AND ($2::bigint IS NULL OR n.parent_id = $2)"#,
    )
    .bind(project_id)
    .bind(chapter_id)
    .execute(&mut *tx)
    .await?;
    let res = sqlx::query(
        r#"INSERT INTO book_jobs (project_id, node_id, kind)
           SELECT n.project_id, n.id, 'section' FROM book_nodes n
           WHERE n.project_id = $1 AND n.kind = 'section'
             AND ($2::bigint IS NULL OR n.parent_id = $2)
             -- 미작성(pending)·앞절수정영향(stale)·실패/과소(needs_review)를 모두 (재)집필 대상으로.
             -- needs_review를 빼면 한 번 실패한 절이 영원히 "이어가기"에서 누락돼 진행이 멈춘다.
             AND n.status IN ('pending','stale','needs_review')
             AND NOT EXISTS (SELECT 1 FROM book_jobs j
                             WHERE j.node_id = n.id AND j.status IN ('pending','running'))
           ORDER BY n.order_index"#,
    )
    .bind(project_id)
    .bind(chapter_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE book_projects SET status='writing', paused=false WHERE id=$1")
        .bind(project_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(res.rows_affected())
}

/// AI 퇴고 적재 — 완료(drafted/approved)된 절을 퇴고 잡(kind='review')으로 큐에 넣는다.
/// 집필이 "brief로 새로 쓰기"라면 퇴고는 "쓴 글을 다듬기"(원문을 입력으로 받아 개선). `chapter_id`가
/// 있으면 그 장만. 이미 진행 중인 잡이 있는 절은 중복 적재하지 않는다. 적재 건수를 반환.
pub async fn enqueue_reviews(
    pool: &sqlx::PgPool,
    project_id: i64,
    chapter_id: Option<i64>,
    directive: &str,
    // 지시문 출처 — "human"(작가) | "model"(비평 등 LLM 산출). D-158.
    origin: &str,
) -> Result<u64, sqlx::Error> {
    let res = sqlx::query(
        r#"INSERT INTO book_jobs (project_id, node_id, kind, directive, directive_origin)
           SELECT n.project_id, n.id, 'review', $3, $4 FROM book_nodes n
           WHERE n.project_id = $1 AND n.kind = 'section'
             AND ($2::bigint IS NULL OR n.parent_id = $2)
             AND n.status IN ('drafted','approved') AND n.content <> ''
             AND NOT EXISTS (SELECT 1 FROM book_jobs j
                             WHERE j.node_id = n.id AND j.status IN ('pending','running'))
           ORDER BY n.order_index"#,
    )
    .bind(project_id)
    .bind(chapter_id)
    .bind(directive.trim())
    .bind(origin)
    .execute(pool)
    .await?;
    // 워커가 처리하도록 일시정지만 해제(집필처럼 status를 writing으로 바꾸진 않음).
    sqlx::query("UPDATE book_projects SET paused=false WHERE id=$1")
        .bind(project_id)
        .execute(pool)
        .await?;
    Ok(res.rows_affected())
}

/// 절 하나만 퇴고 적재(절별). 완료(drafted/approved)이고 본문이 있을 때만, 중복 잡 없을 때만.
/// 적재 건수(0/1)를 반환.
pub async fn enqueue_review_one(
    pool: &sqlx::PgPool,
    project_id: i64,
    node_id: i64,
    directive: &str,
    // 지시문 출처 — "human" | "model" (D-158).
    origin: &str,
) -> Result<u64, sqlx::Error> {
    let res = sqlx::query(
        r#"INSERT INTO book_jobs (project_id, node_id, kind, directive, directive_origin)
           SELECT $1, $2, 'review', $3, $4
           WHERE EXISTS (SELECT 1 FROM book_nodes WHERE id=$2 AND project_id=$1 AND kind='section'
                         AND status IN ('drafted','approved') AND content <> '')
             AND NOT EXISTS (SELECT 1 FROM book_jobs WHERE node_id=$2 AND status IN ('pending','running'))"#,
    )
    .bind(project_id)
    .bind(node_id)
    .bind(directive.trim())
    .bind(origin)
    .execute(pool)
    .await?;
    sqlx::query("UPDATE book_projects SET paused=false WHERE id=$1")
        .bind(project_id)
        .execute(pool)
        .await?;
    Ok(res.rows_affected())
}

/// 저작 스튜디오 역할(role: planner|writer|summarizer)에 배정된 프리셋.
/// 세부 역할(`studio_{role}`)이 배정돼 있으면 그것을, 없으면 기본 `studio`를 쓴다(D-072).
/// 어느 것도 없으면 에러.
pub(crate) async fn studio_preset(state: &AppState, role: &str) -> anyhow::Result<crate::ai::Preset> {
    let secret = &state.config.app_secret;
    if !role.is_empty() {
        if let Some(p) =
            crate::ai::resolve_preset(&state.pool, secret, &format!("studio_{role}")).await?
        {
            return Ok(p);
        }
    }
    crate::ai::resolve_preset(&state.pool, secret, "studio").await?.ok_or_else(|| {
        anyhow::anyhow!("AI 저작 스튜디오 모델이 배정되지 않았습니다(관리자 ▸ AI 모델 관리에서 배정하세요)")
    })
}

/// 요약 블록들을 글자수 예산 안에서 합친다(최근 것 우선 보존).
fn join_budget(summaries: &[String], budget_chars: usize) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut used = 0usize;
    for s in summaries.iter().rev() {
        let n = s.chars().count();
        if used + n > budget_chars && !out.is_empty() {
            break;
        }
        out.push(s);
        used += n;
    }
    out.reverse();
    out.join("\n")
}

/// 문자열의 마지막 n글자(이어쓰기 꼬리).
fn tail_chars(s: &str, n: usize) -> String {
    let total = s.chars().count();
    if total <= n {
        s.to_string()
    } else {
        s.chars().skip(total - n).collect()
    }
}

/// 문자열의 처음 n글자(퇴고 시 직후 절 머리 — 연속성 점검용).
fn head_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_scales_with_context_and_canon_caps() {
        // 작은 컨텍스트일수록 요약예산·RAG·캐논상한이 작아야(§7) 입력 폭주 방지.
        let small = budget_for(8_000);
        let mid = budget_for(32_000);
        let big = budget_for(128_000);
        assert!(small.summary_budget < mid.summary_budget && mid.summary_budget < big.summary_budget);
        assert!(small.rag_k <= mid.rag_k && mid.rag_k <= big.rag_k);
        assert!(small.canon_cap < big.canon_cap);
        // 캐논 상한: 누적 글자가 cap을 넘으면 잘린다(단, 최소 1개는 보존).
        let canon = vec!["가".repeat(40), "나".repeat(40), "다".repeat(40)];
        let capped = canon_capped(&canon, 50);
        assert_eq!(capped.len(), 1, "cap 50자면 첫 줄(40자)만");
        assert_eq!(canon_capped(&canon, 0).len(), 3, "cap 0=무제한");
        assert_eq!(canon_capped(&canon, 100).len(), 2, "cap 100자면 두 줄(80자)");
    }

    #[test]
    fn join_budget_keeps_recent_within_limit() {
        let s = vec!["aaaa".into(), "bbbb".into(), "cccc".into()];
        // 예산 8글자 → 최근 2개(bbbb,cccc)만, 순서 보존
        assert_eq!(join_budget(&s, 8), "bbbb\ncccc");
    }

    #[test]
    fn tail_chars_takes_last_n() {
        assert_eq!(tail_chars("abcdef", 3), "def");
        assert_eq!(tail_chars("ab", 5), "ab");
    }

    #[test]
    fn head_chars_takes_first_n() {
        assert_eq!(head_chars("abcdef", 3), "abc");
        assert_eq!(head_chars("ab", 5), "ab");
    }
}
