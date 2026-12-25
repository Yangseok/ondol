//! 집필 문맥 조립 (§6, D-318) — 절 하나를 쓸 때 모델에 함께 보내는 자료를 한 곳에서 모은다.
//! 워커의 집필과 화면의 선택 문장·이어쓰기가 같은 자료를 쓴다.

use std::sync::Arc;

use super::bible::capped_lines;
use super::{canon_capped, join_budget, summary_or_excerpt, Budget, PromptBible, COMPLETE_STATUSES, EXCERPT_SOURCE_SQL, HUMAN_TEXT_SQL};
use crate::domain::writing::keywords;
use crate::AppState;

/// 넣지 못한 자료의 수 — 말없이 빠지면 모델이 왜 그 설정을 몰랐는지 알 수 없다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Omitted {
    /// 글자 상한을 넘어 빠진 캐논.
    pub canon: usize,
    /// 글자 상한을 넘어 줄거리에서 빠진 앞 절 요약.
    pub summaries: usize,
    /// 앞이 바뀌었거나 검토가 필요해 내용을 믿을 수 없어 뺀 앞 절.
    pub stale_summaries: usize,
    /// 글자 상한을 넘어 빠진 인물 관계 (D-326).
    pub relations: usize,
    /// 글자 상한을 넘어 빠진 사건 (D-326).
    pub events: usize,
}

impl Omitted {
    /// 돌려줄 화면이 없는 워커는 로그로 남긴다.
    pub(super) fn log(&self, node_id: i64) {
        if *self != Self::default() {
            tracing::info!("[book] 문맥에서 빠진 자료(node {node_id}): {self:?}");
        }
    }
}

pub struct WritingContext {
    pub(super) bible: Arc<PromptBible>,
    /// 앞 절들의 요약 — 최근 것부터 예산만큼.
    pub(super) rolling: String,
    /// 같은 사건·용어를 다룬 앞 절 "제목: 요약" (§6).
    pub(super) rag: Vec<String>,
    pub(super) canon_cap: usize,
    /// 이 절을 쓸 때의 인물 관계·이 절까지 나온 사건·열린 복선 (D-326) — 뒤 회차의 것은 없다.
    pub(super) relations: Vec<String>,
    pub(super) events: Vec<String>,
    pub(super) open_threads: Vec<String>,
    pub omitted: Omitted,
}

/// 문맥을 만들 재료 — 한 번 읽어 여러 절에 쓴다. 절마다 다시 읽으면 예상이 절 수의 제곱으로 느려진다 (D-327).
pub(crate) struct ContextSource {
    project_id: i64,
    pub(super) bible: Arc<PromptBible>,
    /// 본문이 있는 절, 서사 순서.
    pub(super) sections: Vec<WrittenSection>,
}

pub(super) struct WrittenSection {
    pub order_index: i64,
    pub title: String,
    /// 요약. 없는 절(사람이 고친 절 등)은 본문 발췌로 대신한다.
    pub summary: String,
    /// 집필 문맥에 넣을 수 있는가 — [`usable_in_context`].
    pub usable: bool,
}

impl ContextSource {
    pub(crate) async fn load(pool: &sqlx::PgPool, project_id: i64) -> Result<Self, sqlx::Error> {
        let bible = Arc::new(PromptBible::load(pool, project_id).await?);
        let rows: Vec<(i64, String, String, String, bool)> = sqlx::query_as(&format!(
            "SELECT n.order_index, n.title, n.summary, {EXCERPT_SOURCE_SQL}, {} FROM book_nodes n
              WHERE n.project_id=$1 AND n.kind='section' AND n.content <> ''
              ORDER BY n.order_index",
            usable_in_context("$2")
        ))
        .bind(project_id)
        .bind(COMPLETE_STATUSES)
        .fetch_all(pool)
        .await?;
        let sections = rows
            .into_iter()
            .map(|(order_index, title, summary, content, usable)| WrittenSection {
                order_index,
                title,
                summary: summary_or_excerpt(&summary, &content),
                usable,
            })
            .collect();
        Ok(Self { project_id, bible, sections })
    }
}

/// `node_id`(목차 순서 `order_index`) 절을 쓸 때의 문맥. `query` 는 관련 절을 찾는 말이다.
///
/// `embed` 를 끄면 관련 절을 키워드로만 찾는다 — 임베딩 서버를 부르지 않는다.
pub(crate) async fn load_writing_context(
    state: &AppState,
    source: &ContextSource,
    node_id: i64,
    order_index: i64,
    query: &str,
    budget: &Budget,
    embed: bool,
) -> Result<WritingContext, sqlx::Error> {
    let bible = source.bible.clone();
    let total = source.sections.iter().filter(|s| s.order_index < order_index).count();
    let before: Vec<&WrittenSection> = source.sections.iter().filter(|s| s.order_index < order_index && s.usable).collect();
    let summaries: Vec<&str> = before.iter().map(|s| s.summary.as_str()).collect();
    let (rolling, dropped) = join_budget(&summaries, budget.summary_budget);
    // 롤링 요약(최근)과 달리, 멀리 떨어졌어도 같은 사건/용어를 다룬 절을 끌어와 일관성 유지.
    let rag = rag_related(state, &before, source.project_id, order_index, query, budget.rag_k, embed).await?;
    let (relations, relations_dropped) = capped_lines(bible.relations_at(order_index), budget.story_cap);
    let (events, events_dropped) = capped_lines(bible.events_at(order_index), budget.story_cap);
    let open_threads = bible.open_threads_at(node_id);
    let omitted = Omitted {
        canon: bible.canon().len() - canon_capped(bible.canon(), budget.canon_cap).len(),
        summaries: dropped,
        stale_summaries: total - summaries.len(),
        relations: relations_dropped,
        events: events_dropped,
    };
    Ok(WritingContext { bible, rolling, rag, canon_cap: budget.canon_cap, relations, events, open_threads, omitted })
}

/// 집필 문맥(롤링 요약·관련 절)에 넣을 수 있는 절인가 — `$param` 은 [`COMPLETE_STATUSES`].
///
/// 완성된 절에 더해 **사람 글은 상태와 무관하게** 넣는다. "이어가기"가 다시 쓰지 않아
/// `stale` 로 남는데(D-308), 빼면 뒤 절이 그 절의 내용을 모른 채 쓰인다.
fn usable_in_context(param: &str) -> String {
    format!("(n.status = ANY({param}) OR {HUMAN_TEXT_SQL})")
}

/// pgvector(임베딩 RAG) 사용 가능 여부 — 확장이 설치돼 있을 때만.
pub(super) async fn pgvector_ready(pool: &sqlx::PgPool) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM pg_extension WHERE extname='vector'")
        .fetch_one(pool)
        .await
        .map(|n| n > 0)
        .unwrap_or(false)
}

/// 임베딩 코사인 유사도로 관련 절 K개 "제목: 요약". (벡터 리터럴은 부동소수라 인라인 안전.)
async fn vector_search(
    pool: &sqlx::PgPool,
    project_id: i64,
    order_index: i64,
    query: &[f32],
    k: usize,
) -> Result<Vec<String>, sqlx::Error> {
    let lit = format!(
        "[{}]",
        query.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(",")
    );
    let rows: Vec<(String, String, String)> = sqlx::query_as(&format!(
        "SELECT n.title, n.summary, n.content FROM book_embeddings e JOIN book_nodes n ON n.id = e.node_id
         WHERE n.project_id=$1 AND n.order_index < $2 AND n.content <> '' AND {}
         ORDER BY e.embedding <=> '{lit}'::vector LIMIT $3",
        usable_in_context("$4")
    ))
    .bind(project_id)
    .bind(order_index)
    .bind(k as i64)
    .bind(COMPLETE_STATUSES)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(t, s, c)| format!("{}: {}", t.trim(), summary_or_excerpt(&s, &c)))
        .collect())
}

/// RAG(§6): pgvector+임베더가 있으면 **임베딩 유사도**로, 없으면 **키워드 점수**로 관련 절 K개.
async fn rag_related(
    state: &AppState,
    before: &[&WrittenSection],
    project_id: i64,
    order_index: i64,
    query: &str,
    k: usize,
    embed: bool,
) -> Result<Vec<String>, sqlx::Error> {
    if k == 0 {
        return Ok(Vec::new());
    }
    let kws = keywords(query);
    if kws.is_empty() {
        return Ok(Vec::new());
    }
    // 1차: 임베딩 RAG(pgvector + embedder 배정 있을 때). 실패하면 키워드로 폴백.
    if embed && pgvector_ready(&state.pool).await {
        if let Ok(Some(ep)) =
            crate::ai::resolve_preset(&state.pool, &state.config.app_secret, "embedder").await
        {
            if !ep.model.trim().is_empty() {
                if let Some(qvec) = crate::ai::embed(&state.http, state.config.ai_timeout(), &ep.base_url, &ep.model, &ep.api_key, query).await
                {
                    if let Ok(rows) = vector_search(&state.pool, project_id, order_index, &qvec, k).await {
                        if !rows.is_empty() {
                            return Ok(rows);
                        }
                    }
                }
            }
        }
    }
    // 2차(기본): 키워드 점수.
    let mut scored: Vec<(usize, String)> = before
        .iter()
        .filter_map(|n| {
            let hay = format!("{} {}", n.title, n.summary);
            let score = kws.iter().filter(|kw| hay.contains(kw.as_str())).count();
            (score > 0).then(|| (score, format!("{}: {}", n.title.trim(), n.summary)))
        })
        .collect();
    scored.sort_by_key(|e| std::cmp::Reverse(e.0));
    Ok(scored.into_iter().take(k).map(|(_, s)| s).collect())
}
