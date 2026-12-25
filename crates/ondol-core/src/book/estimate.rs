//! 실행 전 예상 (D-327) — 모델을 부르지 않고 호출 수·토큰·금액의 범위를 낸다.
//!
//! 워커가 실제로 보내는 글([`super::worker::section_request`] 등)을 그대로 조립해 센다. 글을 따로 흉내 내지 않으므로
//! 프롬프트가 바뀌면 예상도 함께 바뀐다. 아직 쓰지 않은 글(이번에 함께 쓸 앞 절의 요약, 새 본문)은 높은 값에 자리를 더한다.

use sqlx::PgPool;

use super::worker::{minimal_review_request, postprocess_request, review_request, section_request};
use super::{budget_for, studio_preset_for, writable_sql, ContextSource, Omitted, PromptBible, HUMAN_TEXT_SQL, REVISABLE_SQL, SUMMARY_OWED_SQL};
use crate::ai::Preset;
use crate::domain::ai_cost::{add_cost, estimate_cost, estimate_tokens, CallPlan, CostRange, ModelPrice, TokenRange};
use crate::AppState;

/// 후처리가 남기는 요약 하나의 넉넉한 길이(글자). 이번에 함께 쓸 앞 절은 아직 요약이 없다.
const SUMMARY_ROOM: usize = 650;
/// 이어쓰기·교정 요청에 덧붙는 안내문의 넉넉한 길이(글자). 제목·요지는 따로 더한다.
const RETRY_NOTE_ROOM: usize = 400;

/// 금액을 내지 못한 까닭. 화면이 문구를 고른다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CostUnknown {
    /// 쓰는 모델 가운데 단가가 적히지 않은 것이 있다.
    Price,
    /// 출력 상한을 모델에 보내지 않아 얼마나 쓸지 모른다.
    Cap,
    /// 쓰는 모델들의 통화가 다르다(또는 값이 너무 커서 셈할 수 없다).
    Currency,
}

/// 모델 하나를 얼마나 부르는가.
pub(crate) struct ModelUse {
    model: String,
    price: Option<ModelPrice>,
    /// 한 번에 쓸 수 있는 토큰. `None` = 상한을 보내지 않는다.
    cap: Option<u32>,
    calls: CallPlan,
    input: TokenRange,
}

impl ModelUse {
    /// `min_cap` — 형식을 갖춘 답을 받는 작업은 상한이 이보다 작으면 올려 보낸다.
    pub(crate) fn new(preset: &Preset, price: Option<ModelPrice>, min_cap: u32) -> Self {
        Self {
            model: preset.model.trim().to_string(),
            price,
            cap: preset.output_cap().map(|c| c.max(min_cap)),
            calls: CallPlan::default(),
            input: TokenRange { low: 0, high: 0 },
        }
    }

    /// 호출을 더한다 — `input` 은 적게 부를 때와 많이 부를 때의 합이다.
    pub(crate) fn add(&mut self, min_calls: u32, max_calls: u32, input: TokenRange) {
        self.calls.min_calls += min_calls;
        self.calls.max_calls += max_calls;
        self.input.low += input.low;
        self.input.high += input.high;
    }

    /// 많아야 이만큼 쓴다.
    fn out_high(&self) -> Option<i64> {
        self.cap.map(|c| i64::from(c) * i64::from(self.calls.max_calls))
    }
}

/// 모델에 보내는 자료의 수 — 숨긴 것과 못 넣은 것은 들어 있지 않다.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Reads {
    /// 본문을 통째로 읽는 절.
    pub sections: usize,
    /// 요약(또는 발췌)으로 읽는 절 — 리포트만 센다.
    pub summaries: usize,
    pub characters: usize,
    pub canon: usize,
    pub lore: usize,
    pub threads: usize,
}

impl Reads {
    pub(crate) fn of(bible: &PromptBible, omitted_canon: usize) -> Self {
        Self {
            characters: bible.characters().len(),
            canon: bible.canon().len() - omitted_canon,
            lore: bible.lore().len(),
            threads: bible.open_threads().len(),
            ..Self::default()
        }
    }
}

/// 한 작업의 예상.
pub(crate) struct ActionEstimate {
    /// 다루는 절의 수. 리포트처럼 책 전체를 한 번에 읽는 작업은 0.
    pub targets: usize,
    pub calls: CallPlan,
    pub input: TokenRange,
    /// `None` = 상한을 모른다.
    pub out_high: Option<i64>,
    pub cost: Result<CostRange, CostUnknown>,
    /// 쓰는 모델 이름 — 같은 이름은 한 번만.
    pub model: String,
    pub reads: Reads,
}

impl ActionEstimate {
    pub(crate) fn of(targets: usize, uses: Vec<ModelUse>, reads: Reads) -> Self {
        let uses: Vec<ModelUse> = uses.into_iter().filter(|u| u.calls.max_calls > 0).collect();
        let mut models: Vec<&str> = Vec::new();
        for u in &uses {
            if !models.contains(&u.model.as_str()) {
                models.push(&u.model);
            }
        }
        Self {
            targets,
            calls: CallPlan {
                min_calls: uses.iter().map(|u| u.calls.min_calls).sum(),
                max_calls: uses.iter().map(|u| u.calls.max_calls).sum(),
            },
            input: TokenRange { low: uses.iter().map(|u| u.input.low).sum(), high: uses.iter().map(|u| u.input.high).sum() },
            out_high: uses.iter().map(ModelUse::out_high).sum(),
            cost: cost_of(&uses),
            model: models.join(", "),
            reads,
        }
    }
}

fn cost_of(uses: &[ModelUse]) -> Result<CostRange, CostUnknown> {
    if uses.is_empty() || uses.iter().any(|u| u.price.is_none()) {
        return Err(CostUnknown::Price);
    }
    let mut total: Option<CostRange> = None;
    for u in uses {
        let output = u.out_high().map(|high| TokenRange { low: 0, high });
        let one = estimate_cost(u.input, output, u.price.as_ref()).ok_or(CostUnknown::Cap)?;
        total = Some(match total {
            None => one,
            Some(sum) => add_cost(sum, one).ok_or(CostUnknown::Currency)?,
        });
    }
    total.ok_or(CostUnknown::Price)
}

/// 무엇을 — 책 전체, 한 장, 한 절.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Scope {
    Book,
    Chapter(i64),
    Node(i64),
}

/// 아직 모르는 글 `chars` 자의 토큰 — 가장 크게 잡는다.
fn room(chars: usize) -> i64 {
    (chars as i64 * 15 + 9) / 10
}

fn text_tokens(system: &str, user: &str) -> TokenRange {
    let (s, u) = (estimate_tokens(system), estimate_tokens(user));
    TokenRange { low: s.low + u.low, high: s.high + u.high + 1 }
}

/// 집필할 절.
struct SectionTarget {
    node: i64,
    /// 본문은 있고 요약만 못 했다 — 요약 한 번만 부른다.
    summary_only: bool,
}

/// 퇴고할 절과 지시문.
#[derive(Default)]
struct ReviewTarget {
    node: i64,
    directive: String,
    from_model: bool,
    /// 아직 보내지 않은 지시문의 길이(글자).
    unseen: usize,
}

/// 한 종류의 일이 부르는 모델들과 읽는 자료.
struct Work {
    uses: Vec<ModelUse>,
    reads: Reads,
    omitted: Omitted,
}

/// 집필의 예상. 절마다 많아야 네 번 부른다 — 집필, 분량 보충, 교정, 요약.
///
/// 절을 고르는 조건은 [`super::enqueue_sections`] 와 같다: 이미 대기 중인 집필은 지우고 다시 넣으므로 센다.
pub(crate) async fn estimate_sections(state: &AppState, project_id: i64, scope: Scope) -> anyhow::Result<(ActionEstimate, Omitted)> {
    let nodes: Vec<(i64, bool)> = match scope {
        // 한 절을 콕 집은 것은 다시 쓰라는 지시다.
        Scope::Node(id) => vec![(id, false)],
        Scope::Book | Scope::Chapter(_) => {
            sqlx::query_as(&format!(
                "SELECT n.id, {SUMMARY_OWED_SQL} FROM book_nodes n
                  WHERE n.project_id=$1 AND n.kind='section' AND ($2::bigint IS NULL OR n.parent_id=$2)
                    AND n.status IN ('pending','stale','needs_review') AND NOT {HUMAN_TEXT_SQL}
                    AND NOT EXISTS (SELECT 1 FROM book_jobs j WHERE j.node_id=n.id AND j.status='running')
                  ORDER BY n.order_index"
            ))
            .bind(project_id)
            .bind(chapter_of(scope))
            .fetch_all(&state.pool)
            .await?
        }
    };
    let targets = section_targets(nodes);
    let source = ContextSource::load(&state.pool, project_id).await?;
    let work = section_work(state, &source, project_id, &targets).await?;
    Ok((ActionEstimate::of(targets.len(), work.uses, work.reads), work.omitted))
}

/// 목차 순서로 늘어놓은 (절, 요약만 빚졌나). 앞에서 본문을 새로 쓰면 그 뒤의 빚진 절도 본문부터 다시 쓴다 — 워커와 같은 규칙.
fn section_targets(nodes: Vec<(i64, bool)>) -> Vec<SectionTarget> {
    let mut rewritten = false;
    nodes
        .into_iter()
        .map(|(node, owes_summary)| {
            rewritten |= !owes_summary;
            SectionTarget { node, summary_only: !rewritten }
        })
        .collect()
}

async fn section_work(state: &AppState, source: &ContextSource, project_id: i64, targets: &[SectionTarget]) -> anyhow::Result<Work> {
    let (purpose, preset) = studio_preset_for(state, "writer").await?;
    let price = crate::ai::preset_price(&state.pool, &purpose).await?;
    // 요약기를 배정하지 않았으면 집필 모델이 요약도 한다(워커와 같은 규칙).
    let (sum_preset, sum_price) = match studio_preset_for(state, "summarizer").await {
        Ok((purpose, p)) => (p, crate::ai::preset_price(&state.pool, &purpose).await?),
        Err(_) => (preset.clone(), price.clone()),
    };
    let summarizes = crate::ai::writer_from_preset(&sum_preset, &state.http, state.config.ai_timeout()).is_enabled();
    let budget = budget_for(preset.context_window);
    let mut writer = ModelUse::new(&preset, price, 0);
    let mut summarizer = ModelUse::new(&sum_preset, sum_price, 1000);
    let mut reads = Reads::default();
    let mut omitted = Omitted::default();
    for (done, target) in targets.iter().enumerate() {
        let r = section_request(state, source, project_id, target.node, &preset, false).await?;
        if !target.summary_only {
            let first = text_tokens(&r.system, &r.user);
            // 관련 절은 예상에서 키워드로만 찾는다 — 실제로는 임베딩이 다른 절을 고를 수 있다.
            let rag_room = (budget.rag_k * SUMMARY_ROOM).saturating_sub(r.ctx.rag.iter().map(|s| s.chars().count()).sum());
            // 이번에 먼저 쓰는 절이 있으면 그 요약과 꼬리가 새로 들어온다.
            let ahead = if done == 0 { 0 } else { (done * SUMMARY_ROOM).min(budget.summary_budget) + 600 };
            let grown = first.high + room(rag_room + ahead);
            let titles = r.title.chars().count() + r.brief.chars().count();
            let more = estimate_tokens(&r.system).high + room(800 + RETRY_NOTE_ROOM + titles);
            writer.add(1, 3, TokenRange { low: first.low, high: grown * 2 + more + room(RETRY_NOTE_ROOM + titles) });
        }
        if summarizes {
            let (system, user) = postprocess_request(&r.ctx, if target.summary_only { &r.written } else { "" }, &r.writing_lang);
            let base = text_tokens(&system, &user);
            // 새 본문은 집필과 보충을 이은 것이다. 상한을 모르면 목표 분량의 세 배로 본다.
            let body = if target.summary_only {
                0
            } else {
                writer.cap.map_or_else(|| room((r.target_chars.max(2_000) * 3) as usize), |cap| i64::from(cap) * 2)
            };
            summarizer.add(1, 1, TokenRange { low: base.low, high: base.high + body });
        }
        reads = Reads::of(&r.ctx.bible, r.ctx.omitted.canon);
        omitted = r.ctx.omitted;
    }
    Ok(Work { uses: vec![writer, summarizer], reads, omitted })
}

/// 퇴고의 예상. 절마다 한 번, 답이 모자라면 한 번 더 부른다. `directive_chars` 는 아직 보내지 않은 지시문의 길이다.
pub(crate) async fn estimate_reviews(
    state: &AppState,
    project_id: i64,
    scope: Scope,
    directive_chars: usize,
) -> anyhow::Result<(ActionEstimate, Omitted)> {
    let nodes = review_targets(&state.pool, project_id, scope).await?;
    let targets: Vec<ReviewTarget> = nodes.into_iter().map(|node| ReviewTarget { node, unseen: directive_chars, ..Default::default() }).collect();
    reviews(state, project_id, &targets).await
}

/// 절마다 지시문이 정해진 퇴고(비평 적용)의 예상. 퇴고할 수 없는 절은 빼고, 같은 절이 두 번 나오면 앞엣것만 센다
/// — 적재([`super::enqueue_review_one`])도 그렇게 한다.
pub(crate) async fn estimate_directed_reviews(
    state: &AppState,
    project_id: i64,
    scope: Scope,
    directive_of: impl Fn(i64) -> Option<String>,
) -> anyhow::Result<(ActionEstimate, Omitted)> {
    let nodes = review_targets(&state.pool, project_id, scope).await?;
    let targets: Vec<ReviewTarget> = nodes
        .into_iter()
        .filter_map(|node| Some(ReviewTarget { node, directive: directive_of(node)?, from_model: true, unseen: 0 }))
        .collect();
    reviews(state, project_id, &targets).await
}

async fn reviews(state: &AppState, project_id: i64, targets: &[ReviewTarget]) -> anyhow::Result<(ActionEstimate, Omitted)> {
    let source = ContextSource::load(&state.pool, project_id).await?;
    let work = review_work(state, &source, project_id, targets).await?;
    Ok((ActionEstimate::of(targets.len(), work.uses, work.reads), work.omitted))
}

async fn review_work(state: &AppState, source: &ContextSource, project_id: i64, targets: &[ReviewTarget]) -> anyhow::Result<Work> {
    let (purpose, preset) = studio_preset_for(state, "writer").await?;
    let price = crate::ai::preset_price(&state.pool, &purpose).await?;
    let mut editor = ModelUse::new(&preset, price, 0);
    let mut reads = Reads::default();
    let mut omitted = Omitted::default();
    for (done, t) in targets.iter().enumerate() {
        let origin = if t.from_model { "model" } else { "human" };
        let r = review_request(state, source, project_id, t.node, &preset, &t.directive, origin).await?;
        let (system, user) = minimal_review_request(&r, &t.directive, origin);
        let (first, again) = (text_tokens(&r.system, &r.user), text_tokens(&system, &user));
        // 지시문은 안내 문장과 함께 들어간다.
        let directive = if t.unseen == 0 { 0 } else { room(t.unseen + RETRY_NOTE_ROOM) };
        // 앞 절을 먼저 퇴고하면 그 끝부분이 달라져 들어온다.
        let ahead = if done == 0 { 0 } else { room(400) };
        editor.add(1, 2, TokenRange { low: first.low, high: first.high + again.high + ahead + directive * 2 });
        reads = Reads { sections: targets.len(), threads: 0, ..Reads::of(&r.bible, r.omitted.canon) };
        omitted = r.omitted;
    }
    Ok(Work { uses: vec![editor], reads, omitted })
}

/// "재개"의 예상 — 대기 중인 집필과 퇴고를 더한다. 워커가 건너뛸 잡(그사이 작가가 고친 절, 숨기기 전에 받은 비평의
/// 퇴고)은 세지 않는다 — 선점과 같은 조건을 쓴다.
/// 집필이 하나라도 있으면 `true` 를 함께 준다.
pub(crate) async fn estimate_resume(state: &AppState, project_id: i64) -> anyhow::Result<(ActionEstimate, bool)> {
    let jobs: Vec<(i64, String, String, bool, bool)> = sqlx::query_as(&format!(
        "SELECT j.node_id, j.kind, j.directive, j.directive_origin='model', {SUMMARY_OWED_SQL}
           FROM book_jobs j JOIN book_projects p ON p.id=j.project_id JOIN book_nodes n ON n.id=j.node_id
          WHERE j.project_id=$1 AND j.status='pending'
            AND ((j.kind='section' AND {}) OR (j.kind='review' AND {REVISABLE_SQL} AND n.content <> ''
                 AND NOT (j.directive_origin='model' AND j.hidden_seq < p.ai_hidden_seq)))
          ORDER BY n.order_index, j.id",
        writable_sql()
    ))
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;
    let (mut writes, mut edits) = (Vec::new(), Vec::new());
    for (node, kind, directive, from_model, owes_summary) in jobs {
        if kind == "section" {
            writes.push((node, owes_summary));
        } else {
            edits.push(ReviewTarget { node, directive, from_model, unseen: 0 });
        }
    }
    let writes = section_targets(writes);
    let source = ContextSource::load(&state.pool, project_id).await?;
    let writing = section_work(state, &source, project_id, &writes).await?;
    let editing = review_work(state, &source, project_id, &edits).await?;
    let reads = Reads { sections: editing.reads.sections, ..if writes.is_empty() { editing.reads } else { writing.reads } };
    let uses = writing.uses.into_iter().chain(editing.uses).collect();
    Ok((ActionEstimate::of(writes.len() + edits.len(), uses, reads), !writes.is_empty()))
}

/// 퇴고할 절 — [`super::enqueue_reviews`] 와 같은 조건.
async fn review_targets(pool: &PgPool, project_id: i64, scope: Scope) -> Result<Vec<i64>, sqlx::Error> {
    let node = if let Scope::Node(id) = scope { Some(id) } else { None };
    sqlx::query_scalar(
        "SELECT n.id FROM book_nodes n
          WHERE n.project_id=$1 AND n.kind='section' AND ($2::bigint IS NULL OR n.parent_id=$2) AND ($3::bigint IS NULL OR n.id=$3)
            AND n.status IN ('drafted','approved') AND n.content <> ''
            AND NOT EXISTS (SELECT 1 FROM book_jobs j WHERE j.node_id=n.id AND j.status IN ('pending','running'))
          ORDER BY n.order_index",
    )
    .bind(project_id)
    .bind(chapter_of(scope))
    .bind(node)
    .fetch_all(pool)
    .await
}

fn chapter_of(scope: Scope) -> Option<i64> {
    if let Scope::Chapter(id) = scope { Some(id) } else { None }
}
