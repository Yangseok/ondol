//! AI 저작 스튜디오 집필 엔진 (D-070).
//!
//! 게시판과 무관한 독립 도메인. **섹션 1개 = 생성 1회**를 백그라운드 워커가 순차 처리한다.
//! 컨텍스트는 원문이 아니라 **캐논(불변 원문) + 롤링 요약 + 직전 꼬리 + brief**로 조립해
//! 책이 길어도 입력 토큰을 일정하게 유지한다(일관성 §3.5/§6).

use crate::AppState;

/// 집필 진행 이벤트 — 연결된 outline 화면에 WebSocket으로 푸시한다(D-070).
/// 단일 프로젝트의 한 절 상태 변화(대기→생성 중→완료/검토필요)를 나타낸다.
#[derive(Clone, serde::Serialize)]
pub struct ProgressEvent {
    pub project_id: i64,
    pub node_id: i64,
    pub status: String,
    pub char_count: i64,
}

/// 현재 노드 상태를 DB에서 읽어 진행 이벤트로 발신한다(베스트에포트 — 구독자 없으면 무시).
/// 단일 진실원(DB)에서 읽어 보내므로 보내는 쪽에서 상태를 직접 계산하지 않는다.
async fn emit_node(state: &AppState, project_id: i64, node_id: i64) {
    if let Ok((status, char_count)) =
        sqlx::query_as::<_, (String, i64)>("SELECT status, char_count FROM book_nodes WHERE id=$1")
            .bind(node_id)
            .fetch_one(&state.pool)
            .await
    {
        let _ = state
            .book_progress
            .send(ProgressEvent { project_id, node_id, status, char_count });
    }
}

/// 워커 advisory lock 키(다중 인스턴스 중 1개만). mail=727003·file=727004 다음.
const LOCK_BOOK_JOBS: i64 = 727_005;
/// 한 틱에 처리할 최대 섹션 수(LLM이 느려 틱이 과도하게 길지 않게).
const PER_TICK: usize = 3;
/// 섹션 생성 최대 재시도.
const MAX_ATTEMPTS: i64 = 3;
/// 한 프로젝트에서 최근 잡이 이만큼 연속 실패하면 자동 일시정지(LLM 낭비·과열 방지).
const AUTO_PAUSE_FAILS: i64 = 3;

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
/// 이미 대기/진행 중인 잡이 있는 섹션은 중복 적재하지 않는다. 적재 건수를 반환.
pub async fn enqueue_sections(
    pool: &sqlx::PgPool,
    project_id: i64,
    chapter_id: Option<i64>,
) -> Result<u64, sqlx::Error> {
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
    .execute(pool)
    .await?;
    sqlx::query("UPDATE book_projects SET status='writing', paused=false WHERE id=$1")
        .bind(project_id)
        .execute(pool)
        .await?;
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
) -> Result<u64, sqlx::Error> {
    let res = sqlx::query(
        r#"INSERT INTO book_jobs (project_id, node_id, kind, directive)
           SELECT n.project_id, n.id, 'review', $3 FROM book_nodes n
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
) -> Result<u64, sqlx::Error> {
    let res = sqlx::query(
        r#"INSERT INTO book_jobs (project_id, node_id, kind, directive)
           SELECT $1, $2, 'review', $3
           WHERE EXISTS (SELECT 1 FROM book_nodes WHERE id=$2 AND project_id=$1 AND kind='section'
                         AND status IN ('drafted','approved') AND content <> '')
             AND NOT EXISTS (SELECT 1 FROM book_jobs WHERE node_id=$2 AND status IN ('pending','running'))"#,
    )
    .bind(project_id)
    .bind(node_id)
    .bind(directive.trim())
    .execute(pool)
    .await?;
    sqlx::query("UPDATE book_projects SET paused=false WHERE id=$1")
        .bind(project_id)
        .execute(pool)
        .await?;
    Ok(res.rows_affected())
}

/// 다중 인스턴스 안전 진입점.
pub async fn process_queue(state: &AppState) -> anyhow::Result<()> {
    let mut conn = state.pool.acquire().await?;
    let (got,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_lock($1)")
        .bind(LOCK_BOOK_JOBS)
        .fetch_one(&mut *conn)
        .await?;
    if !got {
        return Ok(());
    }
    let result = run(state).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(LOCK_BOOK_JOBS)
        .execute(&mut *conn)
        .await;
    result
}

async fn run(state: &AppState) -> anyhow::Result<()> {
    // 고아 상태 회수(§E). advisory lock을 쥔 채 진입했으므로 이 인스턴스가 유일한 처리자다 →
    // 남아 있는 'running' 잡은 모두 이전(중단된) 프로세스가 남긴 고아이니 즉시 되돌린다(서버
    // 재시작 시 다음 처리에 바로 포함 — 300초를 기다릴 필요 없음). 진행 중이던 노드 상태도
    // 복구해 "이어가기"·표시·재처리가 막히지 않게 한다. (워커는 틱마다 순차 실행되어 진입 시점에
    // 정상적인 running/generating은 존재하지 않으므로 안전.)
    sqlx::query("UPDATE book_jobs SET status='pending' WHERE status='running'")
        .execute(&state.pool)
        .await?;
    sqlx::query("UPDATE book_nodes SET status='pending' WHERE status='generating'")
        .execute(&state.pool)
        .await?;
    sqlx::query("UPDATE book_nodes SET status='drafted' WHERE status='reviewing'")
        .execute(&state.pool)
        .await?;

    for _ in 0..PER_TICK {
        // paused 아닌 프로젝트의 다음 pending 잡 1개(집필=section, 퇴고=review).
        let job: Option<(i64, i64, i64, i64, String, String)> = sqlx::query_as(
            r#"SELECT j.id, j.project_id, j.node_id, j.attempts, j.kind, j.directive
               FROM book_jobs j JOIN book_projects p ON p.id = j.project_id
               WHERE j.status='pending' AND j.kind IN ('section','review') AND NOT p.paused
               ORDER BY j.id LIMIT 1"#,
        )
        .fetch_optional(&state.pool)
        .await?;
        let Some((job_id, project_id, node_id, attempts, kind, directive)) = job else {
            break;
        };
        let is_review = kind == "review";
        sqlx::query("UPDATE book_jobs SET status='running', heartbeat_at=now(), attempts=attempts+1 WHERE id=$1")
            .bind(job_id)
            .execute(&state.pool)
            .await?;
        // 작업 시작을 노드 상태로 표시 + 실시간 푸시. 집필=generating("생성 중…"),
        // 퇴고=reviewing("퇴고 중…"). (집필 전이 누락 버그도 함께 해소됨.)
        if is_review {
            sqlx::query("UPDATE book_nodes SET status='reviewing' WHERE id=$1 AND status IN ('drafted','approved')")
                .bind(node_id)
                .execute(&state.pool)
                .await?;
        } else {
            sqlx::query("UPDATE book_nodes SET status='generating' WHERE id=$1 AND status IN ('pending','stale','needs_review')")
                .bind(node_id)
                .execute(&state.pool)
                .await?;
        }
        emit_node(state, project_id, node_id).await;

        let result = if is_review {
            process_review(state, project_id, node_id, &directive).await
        } else {
            process_one(state, project_id, node_id).await
        };
        match result {
            Ok(()) => {
                sqlx::query("UPDATE book_jobs SET status='done' WHERE id=$1")
                    .bind(job_id)
                    .execute(&state.pool)
                    .await?;
                emit_node(state, project_id, node_id).await; // → "완료 N자"/"퇴고됨"/"검토 필요"
            }
            Err(e) => {
                tracing::warn!("{}(node {node_id}) 실패: {e}", if is_review { "퇴고" } else { "섹션 생성" });
                let failed = attempts + 1 >= MAX_ATTEMPTS;
                sqlx::query("UPDATE book_jobs SET status=$2, last_error=$3 WHERE id=$1")
                    .bind(job_id)
                    .bind(if failed { "failed" } else { "pending" })
                    .bind(e.to_string())
                    .execute(&state.pool)
                    .await?;
                if failed {
                    // 집필 실패→needs_review(재집필 대상). 퇴고 실패→drafted로 복귀(원문 보존).
                    let revert = if is_review { "drafted" } else { "needs_review" };
                    sqlx::query("UPDATE book_nodes SET status=$2 WHERE id=$1")
                        .bind(node_id)
                        .bind(revert)
                        .execute(&state.pool)
                        .await?;
                    emit_node(state, project_id, node_id).await;
                    // 최근 잡이 연속 실패면 프로젝트 자동 일시정지(모델 오류·과열 방지).
                    let (recent_fails,): (i64,) = sqlx::query_as(
                        "SELECT COUNT(*) FILTER (WHERE status='failed')
                         FROM (SELECT status FROM book_jobs WHERE project_id=$1 ORDER BY id DESC LIMIT $2) t",
                    )
                    .bind(project_id)
                    .bind(AUTO_PAUSE_FAILS)
                    .fetch_one(&state.pool)
                    .await?;
                    if recent_fails >= AUTO_PAUSE_FAILS {
                        sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
                            .bind(project_id)
                            .execute(&state.pool)
                            .await?;
                        tracing::warn!("연속 실패로 프로젝트 {project_id} 자동 일시정지");
                    }
                }
            }
        }
    }

    // 모든 섹션이 채워진 프로젝트는 초고 완료로.
    sqlx::query(
        r#"UPDATE book_projects p SET status='drafted'
           WHERE p.status='writing'
             AND EXISTS (SELECT 1 FROM book_nodes n WHERE n.project_id=p.id AND n.kind='section')
             AND NOT EXISTS (SELECT 1 FROM book_nodes n
                             WHERE n.project_id=p.id AND n.kind='section'
                               AND n.status NOT IN ('drafted','approved','reviewed'))"#,
    )
    .execute(&state.pool)
    .await?;
    Ok(())
}

/// 작품 바이블(캐릭터·세계관)을 프롬프트용 짧은 줄로 조립(집필·퇴고 공용, §1).
async fn fetch_bible(
    pool: &sqlx::PgPool,
    project_id: i64,
) -> Result<(Vec<String>, Vec<String>), sqlx::Error> {
    let characters: Vec<String> = sqlx::query_as::<_, (String, String, String, String, String)>(
        "SELECT name, role, personality, voice, motivation FROM book_characters WHERE project_id=$1 ORDER BY order_index, id",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|(n, r, p, v, m)| {
        let mut s = n.trim().to_string();
        if !r.trim().is_empty() {
            s.push_str(&format!("({})", r.trim()));
        }
        let mut parts: Vec<String> = Vec::new();
        if !p.trim().is_empty() { parts.push(format!("성격 {}", p.trim())); }
        if !v.trim().is_empty() { parts.push(format!("말투 {}", v.trim())); }
        if !m.trim().is_empty() { parts.push(format!("동기 {}", m.trim())); }
        if !parts.is_empty() {
            s.push_str(" — ");
            s.push_str(&parts.join("; "));
        }
        s
    })
    .collect();
    let lore: Vec<String> = sqlx::query_as::<_, (String, String)>(
        r#"SELECT "key", value FROM book_lore WHERE project_id=$1 ORDER BY order_index, id"#,
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|(k, v)| if v.trim().is_empty() { k.trim().to_string() } else { format!("{}: {}", k.trim(), v.trim()) })
    .collect();
    Ok((characters, lore))
}

/// 섹션 한 개 생성: 컨텍스트 조립 → writer 생성 → 요약 갱신 → drafted + revision.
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

async fn process_one(state: &AppState, project_id: i64, node_id: i64) -> anyhow::Result<()> {
    let node: (String, String, i64, i64) = sqlx::query_as(
        "SELECT title, brief, target_chars, order_index FROM book_nodes WHERE id=$1",
    )
    .bind(node_id)
    .fetch_one(&state.pool)
    .await?;
    let (title, brief, target_chars, order_index) = node;
    let project: (String, String, String, String, String) = sqlx::query_as(
        "SELECT kind, tone, pov, synopsis, title FROM book_projects WHERE id=$1",
    )
    .bind(project_id)
    .fetch_one(&state.pool)
    .await?;
    let (kind, tone, pov, synopsis, _ptitle) = project;

    // D-072: 집필은 studio_writer(없으면 studio) 프리셋으로.
    let preset = studio_preset(state, "writer").await?;
    let writer = crate::ai::writer_from_preset(&preset);
    if !writer.is_enabled() {
        anyhow::bail!("writer 모델이 비활성(키/엔드포인트 미설정)");
    }

    // 캐논(불변 원문) — 항상 그대로 주입.
    let canon: Vec<String> =
        sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 ORDER BY id")
            .bind(project_id)
            .fetch_all(&state.pool)
            .await?;
    // 아직 회수 안 된 복선(§3.5) — 회수까지 매 절 주입해 작가가 심은 떡밥을 AI가 잊지 않게.
    let open_threads: Vec<String> = sqlx::query_scalar(
        "SELECT label FROM book_threads WHERE project_id=$1 AND status='open' ORDER BY id",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;
    // 작품 바이블(캐릭터·세계관) 주입 — 인물·설정 일관성(§1).
    let (characters, lore) = fetch_bible(&state.pool, project_id).await?;
    // 롤링 요약 — 직전 완료 섹션들의 요약을 예산 안에서 누적.
    let summaries: Vec<String> = sqlx::query_scalar(
        r#"SELECT summary FROM book_nodes
           WHERE project_id=$1 AND kind='section' AND order_index < $2
             AND status IN ('drafted','approved') AND summary <> ''
           ORDER BY order_index"#,
    )
    .bind(project_id)
    .bind(order_index)
    .fetch_all(&state.pool)
    .await?;
    // 토큰 예산을 모델 컨텍스트 크기에 맞춰 자동 분배(§7) — 작은 모델에서 입력 폭주 방지.
    let budget = budget_for(preset.context_window);
    let rolling = join_budget(&summaries, budget.summary_budget);
    // 키워드 RAG(§6): brief 키워드로 과거 완료 절 중 '관련 절' 요약 K개를 점수순으로.
    // 롤링 요약(최근)과 달리, 멀리 떨어졌어도 같은 사건/용어를 다룬 절을 끌어와 일관성 유지.
    let rag = rag_related(state, project_id, order_index, &brief, budget.rag_k).await?;
    // 직전 섹션 본문 꼬리(자연스러운 이어쓰기).
    let prev: Option<String> = sqlx::query_scalar(
        r#"SELECT content FROM book_nodes
           WHERE project_id=$1 AND kind='section' AND order_index < $2 AND content <> ''
           ORDER BY order_index DESC LIMIT 1"#,
    )
    .bind(project_id)
    .bind(order_index)
    .fetch_optional(&state.pool)
    .await?;
    let prev_full = prev.unwrap_or_default();
    let prev_tail = tail_chars(&prev_full, 600);

    let input = SectionInput {
        title: &title,
        kind: &kind,
        tone: &tone,
        pov: &pov,
        synopsis: &synopsis,
        canon: &canon,
        characters: &characters,
        lore: &lore,
        open_threads: &open_threads,
        rolling_summary: &rolling,
        rag: &rag,
        prev_tail: &prev_tail,
        brief: &brief,
        target_chars,
        canon_cap: budget.canon_cap,
    };
    let (system, user) = build_section_prompt(&input);
    // D-071: 캡 제거 — 유저가 설정한 출력 토큰을 그대로(limit_output 꺼졌으면 writer가 생략).
    let out_tokens = preset.max_tokens();
    let mut content = writer.generate(&system, &user, out_tokens).await?.trim().to_string();
    if content.is_empty() {
        anyhow::bail!("빈 본문이 생성됨");
    }
    // 목표 분량 미달 보충(§E): 결과가 목표의 70% 미만이면 "이어쓰기"로 1회만 더 생성해 잇는다.
    // (한 번만 — 무한 보충/비용 폭증 방지. 그래도 짧으면 아래 품질 게이트가 needs_review로 잡음.)
    if target_chars > 0 && (content.chars().count() as i64) < target_chars * 7 / 10 {
        let cont_user = format!(
            "아래는 '{}' 절의 지금까지 쓴 본문입니다. 같은 흐름·톤·시점으로 자연스럽게 \
             **이어서** 더 써서 약 {}자 분량을 채우세요. 이미 쓴 부분을 반복하지 말고, \
             머리말·사족 없이 이어질 본문만 출력하세요.\n\n--- 지금까지 ---\n{}",
            title.trim(),
            target_chars,
            tail_chars(&content, 800),
        );
        if let Ok(more) = writer.generate(&system, &cont_user, out_tokens).await {
            let more = more.trim();
            if !more.is_empty() {
                content.push_str("\n\n");
                content.push_str(more);
            }
        }
    }
    // 비인접 절 포함 반복 탐지용: 앞선 모든 절의 12자+ 문장 집합(B-2).
    let prior_contents: Vec<String> = sqlx::query_scalar(
        r#"SELECT content FROM book_nodes
           WHERE project_id=$1 AND kind='section' AND order_index < $2 AND content <> ''"#,
    )
    .bind(project_id)
    .bind(order_index)
    .fetch_all(&state.pool)
    .await?;
    let prior_sents: std::collections::HashSet<String> = prior_contents
        .iter()
        .flat_map(|c| sentences(c).filter(|s| s.chars().count() >= 12).map(|s| s.to_string()))
        .collect();
    // 고칠 수 있는 품질 문제(길이·주제이탈·반복) 판정 — 교정 재생성·최종 상태 양쪽에서 사용.
    let issue_of = |c: &str| -> Option<&'static str> {
        quality_check(c, &brief, &prev_full, target_chars)
            .or_else(|| (repeated_against_prior(c, &prior_sents) >= 3).then_some("앞선 절들과 중복 과다"))
    };

    // (a) 교정 재생성 (§E "실패 시 1회 자동 재시도"): needs_review로 넘기기 전에 집필 시점에 고친다.
    // 문제를 구체적으로 지목해 한 번만 다시 쓰게 한다(1회 상한 — 무한 루프·LLM 과열 방지).
    if let Some(reason) = issue_of(&content) {
        let fix_user = format!(
            "{user}\n\n[교정 요청] 직전 초안에 '{reason}' 문제가 있었습니다. \
             앞 절의 문장을 그대로 반복하지 말고, 반드시 이 절의 핵심(「{}」)을 본문에서 다루며 \
             완전히 새로운 문장으로 다시 써 주세요. 머리말·사족 없이 본문만 출력하세요.",
            brief.trim()
        );
        if let Ok(retry) = writer.generate(&system, &fix_user, out_tokens).await {
            let retry = retry.trim();
            if !retry.is_empty() {
                tracing::debug!("교정 재생성(node {node_id}): {reason}");
                content = retry.to_string();
            }
        }
    }
    let cc = content.chars().count() as i64;

    // 후처리(요약 + 자동 캐논 승격 + 복선 회수 + 연속성 모순) — summarizer 1회 호출(§3.5/§5).
    // D-072: 요약은 studio_summarizer(없으면 studio) 프리셋으로. 미배정이면 집필 프리셋 재사용.
    let sum_preset = studio_preset(state, "summarizer").await.unwrap_or_else(|_| preset.clone());
    let summarizer = crate::ai::writer_from_preset(&sum_preset);
    let pp = if summarizer.is_enabled() {
        let (psys, puser) = build_postprocess_prompt(&content, &canon, &open_threads);
        // limit_output이 켜진(유료) 경우에만 의미 — 너무 작으면 JSON이 잘리므로 최소 1000 보장.
        let pp_tokens = sum_preset.max_tokens().max(1000);
        // 구조화 출력으로 스키마(요약+캐논+회수+모순, 문자열 배열)를 강제 → 추론형 모델이
        // 영어/다른 스키마/JSON 덩어리로 답하는 것을 막는다. 미지원 백엔드는 일반 호출 폴백.
        let pp_schema = serde_json::json!({
            "type": "object",
            "properties": {
                "summary": {"type": "string"},
                "canon": {"type": "array", "items": {"type": "string"}},
                "resolved": {"type": "array", "items": {"type": "string"}},
                "contradictions": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["summary"]
        });
        let raw = summarizer.generate_json(&psys, &puser, pp_tokens, pp_schema).await.unwrap_or_default();
        parse_postprocess(&raw)
    } else {
        PostProcess { summary: String::new(), canon: vec![], resolved: vec![], contradictions: vec![] }
    };
    let summary = pp.summary.clone();

    // 최종 상태: 연속성 모순(§3.5#3) → (교정 후에도 남은) 품질 문제 순. 실패 시 needs_review.
    let status = if !pp.contradictions.is_empty() {
        tracing::info!("연속성 모순 needs_review(node {node_id}): {}", pp.contradictions.join(" / "));
        "needs_review"
    } else if let Some(reason) = issue_of(&content) {
        tracing::info!("품질 게이트 needs_review(node {node_id}): {reason}");
        "needs_review"
    } else {
        "drafted"
    };

    sqlx::query(
        "UPDATE book_nodes SET content=$2, summary=$3, char_count=$4, status=$5, updated_at=now() WHERE id=$1",
    )
    .bind(node_id)
    .bind(&content)
    .bind(&summary)
    .bind(cc)
    .bind(status)
    .execute(&state.pool)
    .await?;
    sqlx::query(
        "INSERT INTO book_node_revisions (node_id, content, summary, source, reason) VALUES ($1,$2,$3,'ai','집필')",
    )
    .bind(node_id)
    .bind(&content)
    .bind(&summary)
    .execute(&state.pool)
    .await?;

    // B-1 캐논 자동 승격: 새로 확정된 불변 사실을 book_canon(source='writing')으로. 기존과 중복 제외.
    // (오탐 대비 source로 구분·바이블 UI에서 삭제 가능.)
    for fact in &pp.canon {
        let f = fact.trim();
        if f.is_empty() || canon.iter().any(|c| c.trim().eq_ignore_ascii_case(f)) {
            continue;
        }
        let _ = sqlx::query("INSERT INTO book_canon (project_id, statement, source, locked) VALUES ($1,$2,'writing',false)")
            .bind(project_id)
            .bind(f)
            .execute(&state.pool)
            .await;
    }
    // B-2 복선 자동 회수: 모델이 회수됐다고 한 라벨을 미회수 복선과 강일치(라벨 상호 포함)로 매칭해 닫는다.
    if !pp.resolved.is_empty() {
        let open: Vec<(i64, String)> =
            sqlx::query_as("SELECT id, label FROM book_threads WHERE project_id=$1 AND status='open'")
                .bind(project_id)
                .fetch_all(&state.pool)
                .await?;
        for (tid, label) in open {
            let l = label.trim();
            if l.len() >= 2 && pp.resolved.iter().any(|r| { let r = r.trim(); r == l || r.contains(l) || l.contains(r) }) {
                let _ = sqlx::query("UPDATE book_threads SET status='resolved', resolved_node=$2 WHERE id=$1")
                    .bind(tid)
                    .bind(node_id)
                    .execute(&state.pool)
                    .await;
            }
        }
    }

    // 임베딩 RAG가 켜진 환경(pgvector+embedder)이면 이 절의 임베딩을 적재(베스트에포트, §6 2차).
    store_embedding(state, project_id, node_id, &summary, &content).await;
    Ok(())
}

/// 절 요약(없으면 본문)을 임베딩해 book_embeddings에 upsert. pgvector/embedder 미설정 시 no-op.
async fn store_embedding(state: &AppState, _project_id: i64, node_id: i64, summary: &str, content: &str) {
    if !pgvector_ready(&state.pool).await {
        return;
    }
    let Ok(Some(ep)) = crate::ai::resolve_preset(&state.pool, &state.config.app_secret, "embedder").await
    else {
        return;
    };
    if ep.model.trim().is_empty() {
        return;
    }
    let text = if summary.trim().is_empty() { content } else { summary };
    if let Some(v) = crate::ai::embed(&ep.base_url, &ep.model, &ep.api_key, text).await {
        let lit = format!("[{}]", v.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(","));
        let _ = sqlx::query(&format!(
            "INSERT INTO book_embeddings (node_id, embedding) VALUES ($1, '{lit}'::vector)
             ON CONFLICT (node_id) DO UPDATE SET embedding=EXCLUDED.embedding"
        ))
        .bind(node_id)
        .execute(&state.pool)
        .await;
    }
}

/// 섹션 한 개 퇴고: 기존 본문을 입력으로 받아 일관성·연속성·반복·캐릭터·문체 관점으로 다듬는다.
/// 결과는 새 버전(source='ai_review', reason=수정메모)으로 보관하고 본문을 교체, 상태는 reviewed.
async fn process_review(
    state: &AppState,
    project_id: i64,
    node_id: i64,
    directive: &str,
) -> anyhow::Result<()> {
    let (title, content, summary, order_index, target_chars): (String, String, String, i64, i64) =
        sqlx::query_as(
            "SELECT title, content, summary, order_index, target_chars FROM book_nodes WHERE id=$1",
        )
        .bind(node_id)
        .fetch_one(&state.pool)
        .await?;
    if content.trim().is_empty() {
        anyhow::bail!("퇴고할 본문이 비어 있음");
    }
    let (pkind, tone, pov, synopsis): (String, String, String, String) =
        sqlx::query_as("SELECT kind, tone, pov, synopsis FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_one(&state.pool)
            .await?;

    // D-072: 퇴고는 집필과 같은 studio_writer(없으면 studio) 프리셋 사용.
    let preset = studio_preset(state, "writer").await?;
    let editor = crate::ai::writer_from_preset(&preset);
    if !editor.is_enabled() {
        anyhow::bail!("writer(퇴고) 모델이 비활성(키/엔드포인트 미설정)");
    }

    // 캐논(불변 원문) + 전체 줄거리 요약(앞뒤 일관성) + 직전 꼬리/직후 머리(연속성).
    let canon: Vec<String> =
        sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 ORDER BY id")
            .bind(project_id)
            .fetch_all(&state.pool)
            .await?;
    let summaries: Vec<String> = sqlx::query_scalar(
        "SELECT summary FROM book_nodes WHERE project_id=$1 AND kind='section' AND summary<>'' ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;
    let budget = budget_for(preset.context_window);
    let outline = join_budget(&summaries, budget.summary_budget);
    let prev: Option<String> = sqlx::query_scalar(
        "SELECT content FROM book_nodes WHERE project_id=$1 AND kind='section' AND order_index<$2 AND content<>'' ORDER BY order_index DESC LIMIT 1",
    )
    .bind(project_id).bind(order_index).fetch_optional(&state.pool).await?;
    let next: Option<String> = sqlx::query_scalar(
        "SELECT content FROM book_nodes WHERE project_id=$1 AND kind='section' AND order_index>$2 AND content<>'' ORDER BY order_index ASC LIMIT 1",
    )
    .bind(project_id).bind(order_index).fetch_optional(&state.pool).await?;
    let (characters, lore) = fetch_bible(&state.pool, project_id).await?;

    let input = ReviewInput {
        title: &title,
        kind: &pkind,
        tone: &tone,
        pov: &pov,
        synopsis: &synopsis,
        canon: &canon,
        characters: &characters,
        lore: &lore,
        outline: &outline,
        prev_tail: &prev.map(|c| tail_chars(&c, 400)).unwrap_or_default(),
        next_head: &next.map(|c| head_chars(&c, 400)).unwrap_or_default(),
        content: &content,
        directive,
        canon_cap: budget.canon_cap,
        target_chars,
    };
    let (system, user) = build_review_prompt(&input);
    // 구조화 출력으로 {revised, note}를 강제 → 추론형 모델이 머리말·여러 버전·제목을 본문에
    // 쏟아내 발행본을 망가뜨리던 문제 차단. 미지원 백엔드는 일반 호출 폴백.
    let schema = serde_json::json!({
        "type": "object",
        "properties": {"revised": {"type": "string"}, "note": {"type": "string"}},
        "required": ["revised"]
    });
    let out_tokens = preset.max_tokens(); // D-071: 캡 제거(유저값), limit_output 꺼지면 writer가 생략
    // 한 번의 (system,user) 호출 → 파싱·정화한 (본문, 메모)을 돌려주는 헬퍼.
    let run = |sys: String, usr: String| {
        let editor = &editor;
        let schema = schema.clone();
        async move {
            let raw = editor.generate_json(&sys, &usr, out_tokens, schema).await?;
            let (body, note) = parse_review(&raw);
            // 안전망: 형식을 어겨 새어든 머리말·제목·헤딩·여러 버전 라인을 제거.
            anyhow::Ok((sanitize_review_body(&body).trim().to_string(), note))
        }
    };

    let orig_len = content.chars().count() as i64;
    // 목표 분량(미지정이면 원문 길이 기준). 결과가 이 분량의 70% 미만이면 "충분치 않음"으로 본다.
    let want = if target_chars > 0 { target_chars } else { orig_len };

    // ① 풍부한 컨텍스트 프롬프트로 1차 시도.
    let (mut revised, mut note) = run(system, user).await?;
    // ② 부족(빈 결과/과소 분량)하면 — 추론형 모델이 큰 프롬프트에서 JSON을 무시하고
    //    여러 버전 채팅을 뱉어 한 토막만 남는 경우 — 컨텍스트를 걷어낸 '최소 프롬프트'로 1회 재시도.
    //    (작은 프롬프트에선 같은 모델도 스키마를 잘 지킨다는 점을 이용.)
    if revised.is_empty() || (revised.chars().count() as i64) < want * 7 / 10 {
        let (msys, muser) = build_review_prompt_minimal(&title, &content, directive, target_chars);
        if let Ok((r2, n2)) = run(msys, muser).await {
            tracing::debug!("퇴고 재시도(node {node_id}, 최소 프롬프트): {}자 → {}자",
                revised.chars().count(),
                r2.chars().count()
            );
            // 더 긴(=덜 축약된) 결과를 채택.
            if r2.chars().count() > revised.chars().count() {
                revised = r2;
                if !n2.trim().is_empty() {
                    note = n2;
                }
            }
        }
    }
    let revised = revised.trim();
    if revised.is_empty() {
        anyhow::bail!("빈 퇴고 결과(모델이 형식을 지키지 않음)");
    }
    // 과잉 삭제/오작동 가드: 결과가 원문의 40% 미만이면 거부(원문 보존 — 워커가 drafted로 복구).
    if orig_len > 0 && (revised.chars().count() as i64) < orig_len * 4 / 10 {
        anyhow::bail!(
            "퇴고 결과가 원문의 40% 미만(과잉 삭제·여러 버전 출력 의심) — 원문 보존: {} → {}자",
            orig_len,
            revised.chars().count()
        );
    }
    let cc = revised.chars().count() as i64;
    let note = if note.trim().is_empty() { "AI 퇴고".to_string() } else { note.trim().to_string() };

    sqlx::query(
        "UPDATE book_nodes SET content=$2, char_count=$3, status='reviewed', updated_at=now() WHERE id=$1",
    )
    .bind(node_id).bind(revised).bind(cc).execute(&state.pool).await?;
    // 직전 본문은 집필 시 이미 revision으로 보관됨. 퇴고본을 새 버전(ai_review)으로 추가.
    sqlx::query(
        "INSERT INTO book_node_revisions (node_id, content, summary, source, reason) VALUES ($1,$2,$3,'ai_review',$4)",
    )
    .bind(node_id).bind(revised).bind(&summary).bind(&note)
    .execute(&state.pool).await?;
    Ok(())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 책 전문을 마크다운으로 컴파일 → (제목, 마크다운). 발행/다운로드용.
pub async fn compile_markdown(
    pool: &sqlx::PgPool,
    project_id: i64,
) -> Result<(String, String), sqlx::Error> {
    let (title, logline): (String, String) =
        sqlx::query_as("SELECT title, logline FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_one(pool)
            .await?;
    let nodes: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let mut md = format!("# {}\n\n", title.trim());
    if !logline.trim().is_empty() {
        md.push_str(&format!("> {}\n\n", logline.trim()));
    }
    for (kind, t, content) in &nodes {
        if kind == "chapter" {
            md.push_str(&format!("\n## {}\n\n", t.trim()));
        } else {
            md.push_str(&format!("### {}\n\n{}\n\n", t.trim(), content.trim()));
        }
    }
    Ok((title, md))
}

/// 게시판 발행용 **요약본 HTML** → (제목, HTML). 본문 전체 대신 표지·목차·장별 요약(가벼움).
/// 전문은 첨부로 올린다(게시글에 10만 자를 직접 넣으면 렌더가 무거워 UX 불리, D-070 §8).
pub async fn compile_board_html(
    pool: &sqlx::PgPool,
    project_id: i64,
) -> Result<(String, String), sqlx::Error> {
    let (title, logline, synopsis): (String, String, String) =
        sqlx::query_as("SELECT title, logline, synopsis FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_one(pool)
            .await?;
    let nodes: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT kind, title, summary FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let mut h = String::new();
    if !logline.trim().is_empty() {
        h.push_str(&format!("<p><em>{}</em></p>\n", esc(logline.trim())));
    }
    if !synopsis.trim().is_empty() {
        h.push_str(&format!("<h2>시놉시스</h2>\n<p>{}</p>\n", esc(synopsis.trim()).replace('\n', "<br>")));
    }
    h.push_str("<h2>목차</h2>\n<ul>\n");
    for (kind, t, _) in &nodes {
        if kind == "chapter" {
            h.push_str(&format!("<li><strong>{}</strong></li>\n", esc(t.trim())));
        } else {
            h.push_str(&format!("<li style=\"margin-left:1em\">{}</li>\n", esc(t.trim())));
        }
    }
    h.push_str("</ul>\n<h2>줄거리 요약</h2>\n");
    for (kind, t, summary) in &nodes {
        if kind == "chapter" {
            h.push_str(&format!("<h3>{}</h3>\n", esc(t.trim())));
        } else if !summary.trim().is_empty() {
            h.push_str(&format!("<p><strong>{}</strong> — {}</p>\n", esc(t.trim()), esc(summary.trim())));
        }
    }
    h.push_str("<p><em>※ 전문은 첨부 파일을 내려받으세요.</em></p>\n");
    Ok((title, h))
}

/// 전체 일관성 점검 리포트 프롬프트(§10). 캐논·캐릭터·미회수 복선·장별 요약으로 모순을 찾는다.
pub fn build_report_prompt(
    canon: &[String],
    characters: &[String],
    open_threads: &[String],
    outline: &str,
) -> (String, String) {
    let system = "당신은 꼼꼼한 소설/논픽션 편집자입니다. 아래 작품 설정과 장별 줄거리 요약을 읽고 \
                  일관성을 점검해 한국어 리포트를 작성하세요. 점검 항목: \
                  ①설정·캐논 모순 ②캐릭터 행동·말투 불일치 ③미회수 복선/떡밥 ④플롯 구멍·시간선 오류 ⑤과도한 반복. \
                  발견된 문제를 항목별로 구체적으로(어느 장/절인지 포함), 문제가 없으면 '문제 없음'이라고 적으세요. 간결하게."
        .to_string();
    let mut u = String::new();
    if !canon.is_empty() {
        u.push_str("[캐논(불변 설정)]\n");
        for c in canon { u.push_str(&format!("- {}\n", c.trim())); }
        u.push('\n');
    }
    if !characters.is_empty() {
        u.push_str("[등장인물]\n");
        for c in characters { u.push_str(&format!("- {}\n", c.trim())); }
        u.push('\n');
    }
    if !open_threads.is_empty() {
        u.push_str("[미회수 복선]\n");
        for t in open_threads { u.push_str(&format!("- {}\n", t.trim())); }
        u.push('\n');
    }
    u.push_str(&format!("[장별 줄거리 요약]\n{}\n\n위 내용으로 일관성 점검 리포트를 작성해 주세요.", outline.trim()));
    (system, u)
}

/// `\cmd{...}` 형태를 내용만 남기고 벗긴다(예: `\text{능력}` → `능력`).
fn unwrap_latex_cmd(s: &str, cmd: &str) -> String {
    let pat = format!("\\{cmd}{{");
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(&pat) {
        out.push_str(&rest[..i]);
        let after = &rest[i + pat.len()..];
        match after.find('}') {
            Some(j) => {
                out.push_str(&after[..j]);
                rest = &after[j + 1..];
            }
            None => {
                out.push_str(after);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// LLM 리포트에 섞인 간단한 LaTeX 수식을 유니코드 기호로 정리(MathJax 없이 읽히게).
/// `\leftarrow`·`\leq`처럼 부분 문자열이 겹치는 항목은 긴 것부터 치환한다.
fn latex_to_unicode(s: &str) -> String {
    let t = s
        .replace("\\rightarrow", "→")
        .replace("\\leftarrow", "←")
        .replace("\\Rightarrow", "⇒")
        .replace("\\propto", "∝")
        .replace("\\approx", "≈")
        .replace("\\times", "×")
        .replace("\\cdot", "·")
        .replace("\\leq", "≤")
        .replace("\\geq", "≥")
        .replace("\\neq", "≠")
        .replace("\\pm", "±")
        .replace("\\to", "→");
    let t = unwrap_latex_cmd(&t, "text");
    let t = unwrap_latex_cmd(&t, "mathrm");
    // 남은 수식 구분자($) 제거 — 인라인·디스플레이 모두.
    t.replace("$$", "").replace('$', "")
}

/// 일관성 점검 리포트(마크다운)를 안전한 HTML로 렌더(§10). 테이블·취소선 지원,
/// 간단한 LaTeX는 유니코드로 정리, 최종적으로 ammonia로 XSS 정화.
pub fn render_report_html(md: &str) -> String {
    use pulldown_cmark::{html, Options, Parser};
    let cleaned = latex_to_unicode(md);
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    let parser = Parser::new_ext(&cleaned, opts);
    let mut raw_html = String::new();
    html::push_html(&mut raw_html, parser);
    ammonia::clean(&raw_html)
}

// ── 목차 2단계 생성 (D-070 수정): 한 번에 큰 목차를 못 만드는 로컬/추론형 모델 대응. ──────
// 1단계로 '장 제목'만, 2단계로 각 장의 '절'을 생성 → 각 호출이 작아 모델 무관하게 안정적.

/// 목차 생성용 기획 컨텍스트(1·2단계 공용).
pub struct OutlineCtx<'a> {
    pub kind_label: &'a str, // "소설" | "논픽션"
    pub title: &'a str,
    pub genre: &'a str,
    pub logline: &'a str,
    pub tone: &'a str,
    pub synopsis: &'a str,
    pub beats_block: &'a str, // "[플롯 구조]\n- ...\n" 또는 ""
}

/// 1단계: 장(챕터) 제목 `chapters_n`개 생성 프롬프트. (작은 출력이라 모델이 개수를 잘 지킴.)
pub fn build_chapters_prompt(c: &OutlineCtx, chapters_n: i64) -> (String, String) {
    let system = format!(
        "당신은 전문 {} 편집자입니다. 책의 '장(챕터)' 구조만 설계합니다. \
         반드시 JSON만 출력하세요(설명·코드펜스 금지).",
        c.kind_label
    );
    let user = format!(
        "[기획]\n제목: {}\n장르: {}\n로그라인: {}\n톤: {}\n시놉시스:\n{}\n{}\n\
         이야기 흐름(발단→전개→위기→절정→결말)에 따라 **정확히 {}개의 '장'**을 배치하고, \
         각 장의 제목과 그 장에서 다룰 내용 한 줄(focus)을 작성하세요. \
         chapters 배열 길이는 정확히 {}이어야 합니다.\n\
         {{\"chapters\":[{{\"title\":\"장 제목\",\"focus\":\"이 장에서 다룰 핵심 한 줄\"}}]}}",
        c.title, c.genre, c.logline, c.tone, c.synopsis, c.beats_block, chapters_n, chapters_n
    );
    (system, user)
}

/// 2단계: `idx`번째 장(제목 `title`, focus)을 이루는 절 `sections_n`개 생성 프롬프트.
/// 전체 장 목록을 맥락으로 줘 앞뒤 흐름을 잇게 한다.
pub fn build_sections_prompt(
    c: &OutlineCtx,
    all_titles: &[String],
    idx: usize,
    focus: &str,
    sections_n: i64,
) -> (String, String) {
    let system = "당신은 전문 편집자입니다. 주어진 '한 장'을 이루는 '절' 목록만 설계합니다. \
                  반드시 JSON만 출력하세요(설명·코드펜스 금지)."
        .to_string();
    let mut outline = String::new();
    for (i, t) in all_titles.iter().enumerate() {
        let mark = if i == idx { " ← 지금 작성" } else { "" };
        outline.push_str(&format!("{}. {}{}\n", i + 1, t.trim(), mark));
    }
    let cur = all_titles.get(idx).map(|s| s.as_str()).unwrap_or("");
    let user = format!(
        "[작품]\n제목: {}\n시놉시스:\n{}\n\n[전체 장 목록(맥락)]\n{}\n\
         [지금 작성할 장] {}장: {}{}\n\n\
         이 장을 **정확히 {}개의 '절'**로 나눠, 각 절의 제목과 이 절에서 다룰 핵심 1~2문장(brief)을 작성하세요. \
         sections 배열 길이는 정확히 {}이어야 하며, 앞뒤 장과 자연스럽게 이어지게 하세요.\n\
         {{\"sections\":[{{\"title\":\"절 제목\",\"brief\":\"이 절의 핵심 1~2문장\"}}]}}",
        c.title,
        c.synopsis,
        outline.trim_end(),
        idx + 1,
        cur,
        if focus.trim().is_empty() { String::new() } else { format!(" (초점: {})", focus.trim()) },
        sections_n,
        sections_n
    );
    (system, user)
}

/// 1단계 응답 파싱 → (장 제목, focus) 목록. `{"chapters":[{title,focus}]}` 또는 문자열 배열 수용.
pub fn parse_chapters(text: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(extract_json_str(text)) else {
        return Vec::new();
    };
    let arr = v
        .get("chapters")
        .and_then(|c| c.as_array())
        .cloned()
        .or_else(|| v.as_array().cloned())
        .unwrap_or_default();
    arr.iter()
        .filter_map(|it| {
            if let Some(s) = it.as_str() {
                let t = s.trim();
                return (!t.is_empty()).then(|| (t.to_string(), String::new()));
            }
            let o = it.as_object()?;
            let title = o.get("title").or_else(|| o.get("name")).and_then(|x| x.as_str())
                .unwrap_or("").trim().to_string();
            if title.is_empty() {
                return None;
            }
            let focus = o.get("focus").or_else(|| o.get("brief")).or_else(|| o.get("summary"))
                .and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            Some((title, focus))
        })
        .collect()
}

/// 2단계 응답 파싱 → (절 제목, brief) 목록. `{"sections":[{title,brief}]}` 또는 배열 수용.
pub fn parse_sections(text: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(extract_json_str(text)) else {
        return Vec::new();
    };
    let arr = v
        .get("sections")
        .and_then(|c| c.as_array())
        .cloned()
        .or_else(|| v.as_array().cloned())
        .unwrap_or_default();
    arr.iter()
        .filter_map(|it| {
            if let Some(s) = it.as_str() {
                let t = s.trim();
                return (!t.is_empty()).then(|| (t.to_string(), String::new()));
            }
            let o = it.as_object()?;
            let title = o.get("title").or_else(|| o.get("name")).and_then(|x| x.as_str())
                .unwrap_or("").trim().to_string();
            if title.is_empty() {
                return None;
            }
            let brief = o.get("brief").or_else(|| o.get("summary")).or_else(|| o.get("focus"))
                .and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            Some((title, brief))
        })
        .collect()
}

/// 기획 AI 초안 프롬프트 — 제목·장르·아이디어로 로그라인/시놉시스/톤을 JSON으로.
pub fn build_plan_prompt(kind: &str, title: &str, genre: &str, idea: &str) -> (String, String) {
    let system = "당신은 출판 기획자입니다. 주어진 정보로 작품 기획의 빈칸을 채울 초안을 작성합니다. \
                  반드시 아래 JSON만 출력하세요(설명·코드펜스 금지). 모르는 항목은 합리적으로 제안하되, \
                  target_chars는 정수(글자 수)로 출력합니다: \
                  {\"logline\":\"한 문장 로그라인\",\"synopsis\":\"1~2문단 시놉시스\",\
                  \"tone\":\"톤 키워드 몇 개\",\"pov\":\"서술 시점(예: 3인칭 제한적)\",\
                  \"audience\":\"주요 독자층\",\"genre\":\"장르\",\"target_chars\":100000}"
        .to_string();
    let mut u = format!("[종류] {kind}\n[제목] {title}\n");
    if !genre.trim().is_empty() {
        u.push_str(&format!("[장르] {}\n", genre.trim()));
    }
    if !idea.trim().is_empty() {
        u.push_str(&format!("[아이디어/시드]\n{}\n", idea.trim()));
    }
    u.push_str("\n위 정보를 살려 매력적인 로그라인·시놉시스·톤·시점·독자층·장르·목표 분량을 JSON으로 제안해 주세요.");
    (system, u)
}

/// 작품 바이블/복선 AI 제안 컨텍스트 — 기획 메타 + 해당 카테고리의 기존 항목(중복 회피용).
pub struct SuggestCtx<'a> {
    pub kind_label: &'a str, // 소설 | 논픽션
    pub title: &'a str,
    pub genre: &'a str,
    pub logline: &'a str,
    pub synopsis: &'a str,
    pub tone: &'a str,
    pub seed: &'a str,
    pub existing: &'a [String], // 이미 등록된 항목(한 줄 요약)
    pub directive: &'a str,     // 작가의 방향 지시(선택)
}

/// 바이블/복선 후보를 JSON 배열로 제안하는 프롬프트.
/// `target`: canon | character | lore | beat | thread.
/// 출력은 항상 `{"items":[...]}` — 항목 형태는 target별로 다르다(핸들러가 그대로 전달, 프런트가 렌더).
pub fn build_suggest_prompt(target: &str, c: &SuggestCtx) -> (String, String) {
    let schema = match target {
        "character" => "{\"items\":[{\"name\":\"이름\",\"role\":\"역할(주인공/조력자/적대자 등)\",\
            \"personality\":\"성격\",\"voice\":\"말투\",\"motivation\":\"동기\",\"flaw\":\"결점\",\
            \"arc\":\"성장 아크\",\"relationships\":\"다른 인물과의 관계\",\"appearance\":\"외형\"}]}",
        "lore" => "{\"items\":[{\"kind\":\"setting|rule|term|fact 중 하나\",\"key\":\"이름표(짧게)\",\"value\":\"설명\"}]}",
        "beat" => "{\"items\":[{\"label\":\"단계명(발단/전개/위기/절정/결말 등)\",\"description\":\"한 줄 설명\"}]}",
        "thread" => "{\"items\":[{\"label\":\"회수할 복선(떡밥) 한 줄\"}]}",
        // canon (기본)
        _ => "{\"items\":[\"절대 안 바뀌는 핵심 사실 한 줄\"]}",
    };
    let what = match target {
        "character" => "이 작품에 어울리는 새 등장인물",
        "lore" => "세계관·설정 항목(용어/규칙/배경 사실)",
        "beat" => "이야기의 플롯 구조 단계(비트)",
        "thread" => "회수할 복선(떡밥) — 나중에 밝혀질 미끼",
        _ => "절대 불변의 핵심 설정(캐논)",
    };
    let system = format!(
        "당신은 출판 기획자입니다. 주어진 작품 정보를 바탕으로 {what} 후보를 제안합니다. \
         반드시 아래 JSON만 출력하세요(설명·코드펜스 금지): {schema} \
         3~5개를 제안하되, '이미 있는 항목'과 중복되지 않게 새로운 것만 제안하세요. \
         각 항목은 작품의 톤·장르에 일관되게, 한국어로 간결하게 작성하세요."
    );
    let mut u = format!("[종류] {}\n[제목] {}\n", c.kind_label, c.title);
    if !c.genre.trim().is_empty() { u.push_str(&format!("[장르] {}\n", c.genre.trim())); }
    if !c.tone.trim().is_empty() { u.push_str(&format!("[톤] {}\n", c.tone.trim())); }
    if !c.logline.trim().is_empty() { u.push_str(&format!("[로그라인] {}\n", c.logline.trim())); }
    if !c.seed.trim().is_empty() { u.push_str(&format!("[아이디어] {}\n", c.seed.trim())); }
    if !c.synopsis.trim().is_empty() { u.push_str(&format!("[시놉시스]\n{}\n", c.synopsis.trim())); }
    if !c.existing.is_empty() {
        u.push_str("[이미 있는 항목(중복 금지)]\n");
        for e in c.existing { u.push_str(&format!("- {}\n", e.trim())); }
    }
    if !c.directive.trim().is_empty() {
        u.push_str(&format!("\n[작가 지시(최우선 반영)]\n{}\n", c.directive.trim()));
    }
    u.push_str("\n위 작품에 어울리는 새 후보를 JSON으로 제안해 주세요.");
    (system, u)
}

/// 텍스트에서 2글자+ 키워드 추출(중복 제거 없이 순서 보존).
fn keywords(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .map(|w| w.to_string())
        .collect()
}

/// pgvector(임베딩 RAG) 사용 가능 여부 — 확장이 설치돼 있을 때만.
async fn pgvector_ready(pool: &sqlx::PgPool) -> bool {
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
    let rows: Vec<(String, String)> = sqlx::query_as(&format!(
        "SELECT n.title, n.summary FROM book_embeddings e JOIN book_nodes n ON n.id = e.node_id
         WHERE n.project_id=$1 AND n.order_index < $2 AND n.summary <> ''
         ORDER BY e.embedding <=> '{lit}'::vector LIMIT $3"
    ))
    .bind(project_id)
    .bind(order_index)
    .bind(k as i64)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|(t, s)| format!("{}: {}", t.trim(), s.trim())).collect())
}

/// RAG(§6): pgvector+임베더가 있으면 **임베딩 유사도**로, 없으면 **키워드 점수**로 관련 절 K개.
async fn rag_related(
    state: &AppState,
    project_id: i64,
    order_index: i64,
    brief: &str,
    k: usize,
) -> Result<Vec<String>, sqlx::Error> {
    if k == 0 {
        return Ok(Vec::new());
    }
    let kws = keywords(brief);
    if kws.is_empty() {
        return Ok(Vec::new());
    }
    // 1차: 임베딩 RAG(pgvector + embedder 배정 있을 때). 실패하면 키워드로 폴백.
    if pgvector_ready(&state.pool).await {
        if let Ok(Some(ep)) =
            crate::ai::resolve_preset(&state.pool, &state.config.app_secret, "embedder").await
        {
            if !ep.model.trim().is_empty() {
                if let Some(qvec) = crate::ai::embed(&ep.base_url, &ep.model, &ep.api_key, brief).await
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
    let rows: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT title, summary FROM book_nodes
           WHERE project_id=$1 AND kind='section' AND order_index < $2
             AND status IN ('drafted','approved','reviewed') AND summary <> ''
           ORDER BY order_index"#,
    )
    .bind(project_id)
    .bind(order_index)
    .fetch_all(&state.pool)
    .await?;
    let mut scored: Vec<(usize, String)> = rows
        .into_iter()
        .filter_map(|(t, s)| {
            let hay = format!("{t} {s}");
            let score = kws.iter().filter(|kw| hay.contains(kw.as_str())).count();
            if score > 0 {
                Some((score, format!("{}: {}", t.trim(), s.trim())))
            } else {
                None
            }
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(scored.into_iter().take(k).map(|(_, s)| s).collect())
}

/// 품질 게이트(규칙 기반, §10). 통과면 None, 실패면 사유. ①길이 ②주제 이탈 ③직전 절 중복.
/// 문장 분리(마침표·물음표·느낌표·줄바꿈·구두점 기준), 트림된 것만.
fn sentences(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| matches!(c, '.' | '!' | '?' | '\n' | '。'))
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
}

/// 새 본문에서 12자+ 문장 중 앞선 절들(prior)에 이미 나온 것의 개수(비인접 절 반복 탐지, B-2).
fn repeated_against_prior(content: &str, prior: &std::collections::HashSet<String>) -> usize {
    sentences(content)
        .filter(|s| s.chars().count() >= 12 && prior.contains(*s))
        .count()
}

fn quality_check(content: &str, brief: &str, prev: &str, target_chars: i64) -> Option<&'static str> {
    let cc = content.chars().count() as i64;
    // ① 길이: 목표의 절반 미만(최소 200자)
    if cc < (target_chars / 2).max(200) {
        return Some("길이 부족");
    }
    // ② 주제 이탈: brief의 키워드(2글자+)가 본문에 하나도 안 나오면
    let kws: Vec<&str> = brief
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .collect();
    if !kws.is_empty() && !kws.iter().any(|k| content.contains(k)) {
        return Some("주제 이탈(brief 키워드 미반영)");
    }
    // ③ 직전 절과 과도 중복: 12자+ 동일 문장이 3개 이상
    if !prev.trim().is_empty() {
        let prev_sents: std::collections::HashSet<&str> =
            sentences(prev).filter(|s| s.chars().count() >= 12).collect();
        let dup = sentences(content)
            .filter(|s| s.chars().count() >= 12 && prev_sents.contains(*s))
            .count();
        if dup >= 3 {
            return Some("직전 절과 중복 과다");
        }
    }
    // ④ 절 내 자기 반복: 같은 12자+ 문장이 이 절 안에서 2번 이상
    let mut seen: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    for s in sentences(content).filter(|s| s.chars().count() >= 12) {
        let n = seen.entry(s).or_insert(0);
        *n += 1;
        if *n >= 2 {
            return Some("절 내 문장 반복");
        }
    }
    // ⑤ 표현 반복 과다: 같은 3어절(각 2글자+)이 이 절 안에서 5번 이상
    let toks: Vec<&str> = content
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .collect();
    let mut grams: std::collections::HashMap<[&str; 3], u32> = std::collections::HashMap::new();
    for w in toks.windows(3) {
        let n = grams.entry([w[0], w[1], w[2]]).or_insert(0);
        *n += 1;
        if *n >= 5 {
            return Some("표현 반복 과다");
        }
    }
    None
}

/// 책을 (책제목, [(장 제목, 장 본문 HTML)]) 로 컴파일 — 장별 연재 발행·위키 발행 공용.
pub async fn compile_chapters(
    pool: &sqlx::PgPool,
    project_id: i64,
) -> Result<(String, Vec<(String, String)>), sqlx::Error> {
    let (title,): (String,) = sqlx::query_as("SELECT title FROM book_projects WHERE id=$1")
        .bind(project_id)
        .fetch_one(pool)
        .await?;
    let nodes: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let mut chapters: Vec<(String, String)> = Vec::new();
    let mut cur: Option<(String, String)> = None;
    for (kind, t, content) in &nodes {
        if kind == "chapter" {
            if let Some(c) = cur.take() {
                chapters.push(c);
            }
            cur = Some((t.trim().to_string(), String::new()));
        } else if let Some((_, html)) = cur.as_mut() {
            html.push_str(&format!("<h3>{}</h3>\n", esc(t.trim())));
            for para in content.split("\n\n") {
                let p = para.trim();
                if !p.is_empty() {
                    html.push_str(&format!("<p>{}</p>\n", esc(p).replace('\n', "<br>")));
                }
            }
        }
    }
    if let Some(c) = cur.take() {
        chapters.push(c);
    }
    Ok((title, chapters))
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

const REVIEW_NOTE_MARK: &str = "[[수정메모]]";

/// 퇴고 입력(원문 + 일관성 컨텍스트).
pub struct ReviewInput<'a> {
    pub title: &'a str,
    pub kind: &'a str,
    pub tone: &'a str,
    pub pov: &'a str,
    pub synopsis: &'a str,
    pub canon: &'a [String],
    pub characters: &'a [String],
    pub lore: &'a [String],
    pub outline: &'a str,
    pub prev_tail: &'a str,
    pub next_head: &'a str,
    pub content: &'a str,
    /// 작가가 추가로 준 퇴고 방향 지시(선택). 기본 4관점 위에 우선 반영.
    pub directive: &'a str,
    /// 캐논 주입 글자 상한(0=무제한, §7).
    pub canon_cap: usize,
    /// 절당 목표 글자수(0=미지정). 퇴고 결과가 이 분량에 맞도록 유도(요약·축소 방지).
    pub target_chars: i64,
}

/// 퇴고 (system, user) 프롬프트. 4관점: 일관성·연속성/반복·군더더기/캐릭터/문체.
pub fn build_review_prompt(i: &ReviewInput) -> (String, String) {
    let role = if i.kind == "nonfiction" { "논픽션 편집자" } else { "소설 편집자" };
    let mut sys = format!(
        "당신은 노련한 한국어 {role}입니다. 작가의 초고 한 '절'을 퇴고합니다. \
         사건 전개·구조·핵심 설정은 그대로 두고, 다음 관점으로 문장을 다듬으세요: \
         (1) 앞뒤 일관성·연속성 — 설정(캐논)·줄거리와 어긋나는 모순, 시간·사건 충돌 교정 \
         (2) 반복·군더더기 제거 — 이미 설명한 세계관·설정·컨셉의 재설명을 덜어내고, \
             같은 단어·문장·상투적 동작(입술 깨물기 등)의 잦은 반복을 줄임 \
         (3) 캐릭터 말투·성격 일관성 \
         (4) 문체·가독성 — 단조로운 어휘·문장 끝맺음을 다양화하고, 용어의 영어 병기('법칙(Law)' 등)는 한국어로 정리. \
         새로운 설정을 창작하지 말고, 내용을 요약·축약하지 마세요."
    );
    if i.target_chars > 0 {
        // 절당 목표 분량을 명시 → 추론형 모델이 본문을 짧게 압축/요약해 버리는 것을 막는다.
        sys.push_str(&format!(
            " 분량은 원문과 비슷하되 최소 약 {}자 이상을 유지하세요(짧게 줄이지 말 것).",
            i.target_chars
        ));
    } else {
        sys.push_str(" 분량은 원문과 비슷하게 유지하세요.");
    }
    if !i.pov.trim().is_empty() {
        sys.push_str(&format!(" 서술 시점: {}.", i.pov.trim()));
    }
    if !i.tone.trim().is_empty() {
        sys.push_str(&format!(" 톤: {}.", i.tone.trim()));
    }
    if !i.directive.trim().is_empty() {
        // 작가 지시는 기본 관점보다 우선(단, 캐논·설정은 여전히 불변).
        sys.push_str(&format!(
            " 무엇보다 작가의 다음 지시를 최우선으로 반영하세요(단, 위 불변 설정은 지킴): 「{}」.",
            i.directive.trim()
        ));
    }
    sys.push_str(
        " 출력은 아래 JSON만(설명·코드펜스·머리말 금지): \
         {\"revised\":\"다듬은 본문 전체 하나\",\"note\":\"무엇을 왜 고쳤는지 한두 문장(한국어)\"}. \
         revised에는 **본문만** 담으세요 — '다음은'·'제목:'·'버전 1/2/3' 같은 말머리, 마크다운 제목(#), \
         여러 버전 제시, 작가에게 묻는 말은 절대 금지(고친 본문 **하나만**). 영어 병기 금지, 한국어로만.",
    );

    let mut u = String::new();
    if !i.synopsis.trim().is_empty() {
        u.push_str(&format!("[작품 시놉시스]\n{}\n\n", i.synopsis.trim()));
    }
    let canon = canon_capped(i.canon, i.canon_cap);
    if !canon.is_empty() {
        u.push_str("[절대 지켜야 할 설정(불변)]\n");
        for c in &canon {
            u.push_str(&format!("- {}\n", c.trim()));
        }
        u.push('\n');
    }
    if !i.characters.is_empty() {
        u.push_str("[등장인물(말투·성격 일관 유지)]\n");
        for c in i.characters {
            u.push_str(&format!("- {}\n", c.trim()));
        }
        u.push('\n');
    }
    if !i.lore.is_empty() {
        u.push_str("[세계관·설정]\n");
        for l in i.lore {
            u.push_str(&format!("- {}\n", l.trim()));
        }
        u.push('\n');
    }
    if !i.outline.trim().is_empty() {
        u.push_str(&format!("[전체 줄거리 요약(일관성 참고)]\n{}\n\n", i.outline.trim()));
    }
    if !i.prev_tail.trim().is_empty() {
        u.push_str(&format!("[직전 절 끝부분(연결 참고)]\n{}\n\n", i.prev_tail.trim()));
    }
    if !i.next_head.trim().is_empty() {
        u.push_str(&format!("[직후 절 첫부분(연결 참고)]\n{}\n\n", i.next_head.trim()));
    }
    if !i.directive.trim().is_empty() {
        u.push_str(&format!("[작가의 추가 지시 — 최우선 반영]\n{}\n\n", i.directive.trim()));
    }
    u.push_str(&format!(
        "[퇴고할 절: {}]\n--- 초고 시작 ---\n{}\n--- 초고 끝 ---\n\n위 관점{}으로 이 절을 퇴고해 주세요.",
        i.title.trim(),
        i.content.trim(),
        if i.directive.trim().is_empty() { "" } else { "과 작가 지시" }
    ));
    (sys, u)
}

/// 퇴고 재시도용 '최소' 프롬프트 — 컨텍스트(캐논·요약·앞뒤 절)를 모두 걷어내고 본문만 준다.
/// 추론형 모델은 프롬프트가 작을수록 JSON 스키마를 잘 지키므로, 큰 프롬프트에서 여러 버전
/// 채팅으로 망가질 때의 구제책이다(분량은 목표/원문 기준 유지 요구).
pub fn build_review_prompt_minimal(
    title: &str,
    content: &str,
    directive: &str,
    target_chars: i64,
) -> (String, String) {
    let len_req = if target_chars > 0 {
        format!("최소 약 {}자 이상", target_chars)
    } else {
        "원문과 비슷한 분량".to_string()
    };
    let mut sys = format!(
        "당신은 한국어 소설 퇴고 편집자입니다. 주어진 본문 하나를 다듬되 내용을 요약·축약하지 말고 \
         반복·군더더기를 정리하고 문장을 매끄럽게 고치세요. 분량은 {len_req}을 유지하세요. \
         반드시 아래 JSON 하나만 출력하세요(설명·코드펜스·머리말 금지): \
         {{\"revised\":\"다듬은 본문 전체 하나\",\"note\":\"무엇을 왜 고쳤는지 한국어로\"}}. \
         여러 버전·선택지·마크다운 제목(#)·작가에게 묻는 말은 절대 금지(고친 본문 하나만). 한국어로만."
    );
    if !directive.trim().is_empty() {
        sys.push_str(&format!(" 작가의 지시를 최우선 반영: 「{}」.", directive.trim()));
    }
    let user = format!(
        "[퇴고할 절: {}]\n--- 본문 시작 ---\n{}\n--- 본문 끝 ---\n\n이 본문 하나만 다듬어 revised에 전부 담아라.",
        title.trim(),
        content.trim()
    );
    (sys, user)
}

/// 텍스트에서 JSON 본문만 추출(코드펜스·앞뒤 잡음 제거). 첫 '{'~마지막 '}'.
fn extract_json_str(s: &str) -> &str {
    let t = s.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    match (t.find('{'), t.rfind('}')) {
        (Some(a), Some(b)) if b >= a => &t[a..=b],
        _ => t,
    }
}

/// 문자열 목록 정리: 트림·빈값·placeholder 제거·중복 제거·최대 3개(노이즈/폭주 방지).
/// 모델이 빈 배열 대신 "없음"/"none" 같은 자리표시 문자열을 넣는 경우가 있어 걸러낸다
/// (특히 contradictions에 "없음"이 들어가면 needs_review 오탐을 유발).
fn clean_list(v: Vec<String>) -> Vec<String> {
    const PLACEHOLDERS: &[&str] =
        &["없음", "없다", "해당 없음", "해당없음", "n/a", "na", "none", "null", "-", "."];
    let mut out: Vec<String> = Vec::new();
    for s in v {
        let s = s.trim().to_string();
        let low = s.to_lowercase();
        if s.is_empty()
            || PLACEHOLDERS.contains(&low.as_str())
            || out.iter().any(|o| o.eq_ignore_ascii_case(&s))
        {
            continue;
        }
        out.push(s);
        if out.len() >= 3 {
            break;
        }
    }
    out
}

/// 집필 후처리 결과(§3.5/§5): 요약 + 자동 캐논 승격 + 회수된 복선 + 설정 모순(연속성).
pub struct PostProcess {
    pub summary: String,
    pub canon: Vec<String>,
    pub resolved: Vec<String>,
    pub contradictions: Vec<String>,
}

/// 집필 후처리 프롬프트 — 방금 쓴 절을 요약하고, 새로 확정된 불변 사실(캐논)·회수된 복선·
/// 설정 모순을 함께 JSON으로 추출. 요약 1회 호출로 B-1/2/3을 함께 처리(추가 비용 없음).
pub fn build_postprocess_prompt(content: &str, canon: &[String], open_threads: &[String]) -> (String, String) {
    let system = "당신은 소설 편집 보조입니다. 방금 쓴 절을 읽고 아래 JSON만 출력하세요(설명·코드펜스 금지). \
        모든 값은 반드시 **한국어**로 작성합니다. 각 항목은 짧은 한국어 '문자열' 배열입니다(객체·중첩 금지): \
        {\"summary\":\"인물·사건 중심 3~4문장 한국어 요약\",\
        \"canon\":[\"이 절에서 새로 '확정된' 불변 사실(이름/핵심 설정 등), 없으면 빈 배열\"],\
        \"resolved\":[\"이 절에서 회수(해결)된 복선 — 아래 목록의 라벨 그대로, 없으면 빈 배열\"],\
        \"contradictions\":[\"기존 캐논·설정과 '명백히 모순'되는 점만\"]} \
        canon은 정말 변하지 않을 핵심만(추측·일시적 사건 금지, 최대 2개). resolved는 주어진 목록에 있는 것만. \
        contradictions는 **기존 캐논의 구체적 사실과 정면으로 충돌하는 것만** 넣으세요. \
        인물의 성장·심경 변화·새로운 깨달음·능력 각성은 모순이 **아닙니다**. 확실하지 않으면 빈 배열로 두세요.".to_string();
    let mut u = String::new();
    if !canon.is_empty() {
        u.push_str("[이미 등록된 캐논(중복 금지)]\n");
        for c in canon { u.push_str(&format!("- {}\n", c.trim())); }
        u.push('\n');
    }
    if !open_threads.is_empty() {
        u.push_str("[미회수 복선 목록(이 중 회수된 것만 resolved에)]\n");
        for t in open_threads { u.push_str(&format!("- {}\n", t.trim())); }
        u.push('\n');
    }
    u.push_str(&format!("[방금 쓴 절]\n{}\n\n위 절을 분석해 JSON으로 출력하세요.", content.trim()));
    (system, u)
}

/// 후처리 응답을 파싱. JSON이면 우리 키(+대체 키)를 뽑고, **요약 키를 못 찾아도 JSON 덩어리를
/// 요약으로 쓰지 않는다**(예전엔 모델이 다른 스키마로 답하면 거대한 영어 JSON이 요약에 들어갔음).
/// JSON이 아닌 평문이면 그 평문을 요약으로(단, 깨진 JSON처럼 보이면 비움).
pub fn parse_postprocess(raw: &str) -> PostProcess {
    fn pp_str(o: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> String {
        for k in keys {
            if let Some(s) = o.get(*k).and_then(|x| x.as_str()) {
                if !s.trim().is_empty() {
                    return s.trim().to_string();
                }
            }
        }
        String::new()
    }
    fn pp_arr(o: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> Vec<String> {
        for k in keys {
            if let Some(a) = o.get(*k).and_then(|x| x.as_array()) {
                return a.iter().filter_map(|e| e.as_str().map(|s| s.to_string())).collect();
            }
        }
        Vec::new()
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(extract_json_str(raw)) {
        if let Some(o) = v.as_object() {
            return PostProcess {
                summary: pp_str(o, &["summary", "analysis_summary", "요약"]),
                canon: clean_list(pp_arr(o, &["canon", "new_canon"])),
                resolved: clean_list(pp_arr(o, &["resolved", "resolved_threads"])),
                contradictions: clean_list(pp_arr(o, &["contradictions"])),
            };
        }
    }
    // JSON이 아닌 평문만 요약으로. 중괄호/코드펜스로 시작하면 깨진 JSON일 수 있어 요약 비움.
    let t = raw.trim();
    if t.starts_with('{') || t.starts_with("```") || t.starts_with('[') {
        PostProcess { summary: String::new(), canon: vec![], resolved: vec![], contradictions: vec![] }
    } else {
        PostProcess { summary: t.to_string(), canon: vec![], resolved: vec![], contradictions: vec![] }
    }
}

/// 퇴고 응답을 (다듬은 본문, 수정메모)로 분리.
/// ① 구조화 JSON {revised, note}(+대체 키) ② `[[수정메모]]` 구분자 ③ 전체를 본문으로 — 순서로 시도.
fn parse_review(raw: &str) -> (String, String) {
    // ① 구조화 JSON
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(extract_json_str(raw)) {
        if let Some(o) = v.as_object() {
            let body = o.get("revised").or_else(|| o.get("body")).or_else(|| o.get("본문"))
                .and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            if !body.is_empty() {
                let note = o.get("note").or_else(|| o.get("수정메모")).or_else(|| o.get("reason"))
                    .and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                return (body, note);
            }
        }
    }
    // ② [[수정메모]] 구분자
    let t = raw.trim();
    if let Some(pos) = t.find(REVIEW_NOTE_MARK) {
        let body = t[..pos].trim().to_string();
        let note = t[pos + REVIEW_NOTE_MARK.len()..].trim().to_string();
        (body, note)
    } else {
        (t.to_string(), String::new())
    }
}

/// 퇴고 본문에서 메타/여러 버전/꼬리 채팅을 걷어내고 **첫 번째 완결 버전 하나만** 남긴다.
/// 추론형 모델이 한 응답에 "[핵심 변화]…/***구분선/여러 버전/[선택지]/원하시는 톤을…" 식으로
/// 여러 안을 쏟아내도 발행본이 깨지지 않게 하는 안전망. 산문 블록을 못 찾으면 빈 문자열
/// (→ process_review가 거부하고 원문 보존).
fn sanitize_review_body(s: &str) -> String {
    // 1) 선택지/꼬리 채팅이 시작되는 지점부터 잘라낸다(그 뒤는 전부 메타).
    let tail_markers = [
        "[선택지", "**[선택지", "선택지 1", "선택지 2", "세 가지 버전", "두 가지 버전",
        "원하시는 톤", "원하시는 방향", "반영해 드리겠", "선택하시면 됩니다", "말씀해주시면",
    ];
    let mut body = s;
    for m in tail_markers {
        if let Some(p) = body.find(m) {
            body = &body[..p];
        }
    }
    // 2) 구분선('***'/'---') 또는 메타 라벨 라인('#', '[핵심 변화]', '제목:', '버전 N' 등)으로
    //    블록을 나누고, 그 라인 자체는 버린다.
    fn is_divider(t: &str) -> bool {
        let m = t.chars().filter(|c| *c == '*' || *c == '-' || *c == '=' || *c == '_').count();
        m >= 3 && t.chars().all(|c| matches!(c, '*' | '-' | '=' | '_' | ' '))
    }
    fn is_meta(t: &str) -> bool {
        if t.starts_with('#') {
            return true;
        }
        let lab = t.trim_start_matches(['*', '[', ' ']);
        lab.starts_with("제목:")
            || lab.starts_with("제목 :")
            || lab.starts_with("핵심 변화")
            || lab.starts_with("변경")
            || lab.starts_with("버전")
            || t.contains("[핵심 변화]")
            || t.contains("[버전")
            || (t.starts_with("다음은") && (t.contains("버전") || t.contains("다듬") || t.contains("원문")))
    }
    let mut blocks: Vec<Vec<&str>> = vec![Vec::new()];
    for line in body.lines() {
        let t = line.trim();
        if is_divider(t) || is_meta(t) {
            if !blocks.last().unwrap().is_empty() {
                blocks.push(Vec::new());
            }
            continue;
        }
        blocks.last_mut().unwrap().push(line);
    }
    // 3) 한국어가 든(20자+) 첫 산문 블록을 채택(= 첫 번째 완결 버전; 빈/메타 잔여 블록은 건너뜀).
    for b in blocks {
        let txt = b.join("\n").trim().to_string();
        if txt.chars().filter(|c| ('가'..='힣').contains(c)).count() >= 20 {
            return txt;
        }
    }
    String::new()
}

/// 섹션 생성 프롬프트 입력(컨텍스트 조립용 — 순수 함수로 분리해 테스트).
pub struct SectionInput<'a> {
    pub title: &'a str,
    pub kind: &'a str,
    pub tone: &'a str,
    pub pov: &'a str,
    pub synopsis: &'a str,
    pub canon: &'a [String],
    pub characters: &'a [String],
    pub lore: &'a [String],
    /// 아직 회수 안 된 복선 라벨들(§3.5) — 매 절 주입.
    pub open_threads: &'a [String],
    pub rolling_summary: &'a str,
    /// 키워드 RAG로 끌어온 관련 절 "제목: 요약"(§6).
    pub rag: &'a [String],
    pub prev_tail: &'a str,
    pub brief: &'a str,
    pub target_chars: i64,
    /// 캐논 주입 글자 상한(0=무제한). 컨텍스트 크기에 맞춰 budget_for로 산정(§7).
    pub canon_cap: usize,
}

/// 컨텍스트를 (system, user) 프롬프트로 조립. 캐논은 원문, 나머지는 요약·선별(§6).
pub fn build_section_prompt(i: &SectionInput) -> (String, String) {
    let kind_label = if i.kind == "nonfiction" { "논픽션 저자" } else { "소설가" };
    let mut sys = format!("당신은 한국어 {kind_label}입니다.");
    if !i.pov.trim().is_empty() {
        sys.push_str(&format!(" 서술 시점: {}.", i.pov.trim()));
    }
    if !i.tone.trim().is_empty() {
        sys.push_str(&format!(" 톤: {}.", i.tone.trim()));
    }
    sys.push_str(" 머리말·사족 없이 본문만 출력하세요.");
    // 반복 억제(B-1) — 섹션별 독립 생성이라 같은 컨셉·표현이 매 절 되풀이되는 문제 방지.
    sys.push_str(
        " 중요: 세계관·설정·인물의 능력처럼 앞에서 이미 설명한 내용은 \
         다시 설명하지 말고 새로운 사건 전개에 집중하세요. \
         아래 '지금까지의 줄거리'·'직전 단락'과 같은 문장·표현·문장 끝맺음을 반복하지 말고, \
         상투적 동작(입술 깨물기·눈을 질끈 감기 등)과 같은 단어의 잦은 반복을 피해 어휘를 다양하게 쓰세요. \
         용어에 영어를 괄호로 병기하지 마세요(한국어로만).",
    );

    let mut u = String::new();
    if !i.synopsis.trim().is_empty() {
        u.push_str(&format!("[작품 시놉시스]\n{}\n\n", i.synopsis.trim()));
    }
    let canon = canon_capped(i.canon, i.canon_cap);
    if !canon.is_empty() {
        u.push_str("[절대 지켜야 할 설정(불변)]\n");
        for c in &canon {
            u.push_str(&format!("- {}\n", c.trim()));
        }
        u.push('\n');
    }
    if !i.characters.is_empty() {
        u.push_str("[등장인물(말투·성격 일관 유지)]\n");
        for c in i.characters {
            u.push_str(&format!("- {}\n", c.trim()));
        }
        u.push('\n');
    }
    if !i.lore.is_empty() {
        u.push_str("[세계관·설정]\n");
        for l in i.lore {
            u.push_str(&format!("- {}\n", l.trim()));
        }
        u.push('\n');
    }
    if !i.open_threads.is_empty() {
        u.push_str("[아직 회수 안 된 복선(잊지 말 것 — 자연스럽게 유지하거나 적절히 회수)]\n");
        for t in i.open_threads {
            u.push_str(&format!("- {}\n", t.trim()));
        }
        u.push('\n');
    }
    if !i.rolling_summary.trim().is_empty() {
        u.push_str(&format!("[지금까지의 줄거리]\n{}\n\n", i.rolling_summary.trim()));
    }
    if !i.rag.is_empty() {
        u.push_str("[관련 절(참고 — 같은 사건/용어, 일관성 유지)]\n");
        for r in i.rag {
            u.push_str(&format!("- {}\n", r.trim()));
        }
        u.push('\n');
    }
    if !i.prev_tail.trim().is_empty() {
        u.push_str(&format!(
            "[직전 단락 끝(여기서 이어가되, 이 문장들을 그대로 베껴 쓰지 말고 다음 사건으로 전개하세요)]\n{}\n\n",
            i.prev_tail.trim()
        ));
    }
    u.push_str(&format!(
        "[이번 절: {}]\n{}\n\n위 맥락에 모순 없이 이어서, **반드시 이 절의 핵심(「{}」)을 본문에서 다루고**, \
         앞 절의 문장·표현을 반복하지 말고 새로운 전개로 이 절을 약 {}자 분량으로 써 주세요.",
        i.title.trim(),
        i.brief.trim(),
        i.brief.trim(),
        i.target_chars
    ));
    (sys, u)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> SectionInput<'static> {
        SectionInput {
            title: "폭풍우 치는 밤",
            kind: "fiction",
            tone: "서정적",
            pov: "3인칭",
            synopsis: "등대지기 이야기",
            canon: &[],
            characters: &[],
            lore: &[],
            open_threads: &[],
            rolling_summary: "",
            rag: &[],
            prev_tail: "",
            brief: "서린과 노아의 첫 대화",
            target_chars: 2000,
            canon_cap: 0,
        }
    }

    #[test]
    fn report_and_plan_prompts() {
        let (sys, u) = build_report_prompt(
            &["서린은 좌완잡이".to_string()],
            &["서린(주인공) 성격:냉정 말투:존댓말".to_string()],
            &["낡은 편지".to_string()],
            "# 1장\n- 1절: 서린 등장",
        );
        assert!(sys.contains("일관성"));
        assert!(u.contains("캐논") && u.contains("서린은 좌완잡이"));
        assert!(u.contains("미회수 복선") && u.contains("낡은 편지"));
        assert!(u.contains("장별 줄거리") && u.contains("1절: 서린 등장"));

        let (psys, pu) = build_plan_prompt("소설", "등대", "스릴러", "외딴 섬");
        assert!(psys.contains("logline") && psys.contains("synopsis"));
        // 빈칸 전체를 채우도록 시점·독자층·장르·목표 분량까지 JSON 스키마에 포함
        assert!(psys.contains("pov") && psys.contains("audience") && psys.contains("target_chars"));
        assert!(pu.contains("등대") && pu.contains("스릴러") && pu.contains("외딴 섬"));
    }

    #[test]
    fn outline_two_phase_prompts_and_parsers() {
        let ctx = OutlineCtx {
            kind_label: "소설",
            title: "잿빛 세계의 귀환자",
            genre: "판타지",
            logline: "절대자가 현대로 귀환",
            tone: "웅장함",
            synopsis: "판타지 절대자가 현대로 돌아와 질서를 세운다",
            beats_block: "\n[플롯 구조]\n- 각성\n- 귀환\n",
        };
        // 1단계: 장 개수를 명시.
        let (csys, cusr) = build_chapters_prompt(&ctx, 5);
        assert!(csys.contains("장") && csys.contains("JSON"));
        assert!(cusr.contains("정확히 5개의 '장'") && cusr.contains("잿빛 세계의 귀환자"));
        assert!(cusr.contains("각성"), "플롯 비트 주입");

        // 2단계: 특정 장의 절 개수 + 전체 장 목록 맥락.
        let titles = vec!["1장 각성".to_string(), "2장 귀환".to_string(), "3장 대치".to_string()];
        let (ssys, susr) = build_sections_prompt(&ctx, &titles, 1, "귀환 과정", 6);
        assert!(ssys.contains("절"));
        assert!(susr.contains("정확히 6개의 '절'"), "절 개수 지정");
        assert!(susr.contains("2장: 2장 귀환") && susr.contains("← 지금 작성"), "현재 장 표시");
        assert!(susr.contains("귀환 과정"), "focus 주입");

        // 파서: 정상 스키마.
        let cs = parse_chapters(r#"{"chapters":[{"title":"1장","focus":"발단"},{"title":"2장","focus":"전개"}]}"#);
        assert_eq!(cs.len(), 2);
        assert_eq!(cs[0], ("1장".to_string(), "발단".to_string()));
        // 파서: 문자열 배열도 수용.
        let cs2 = parse_chapters(r#"{"chapters":["가","나","다"]}"#);
        assert_eq!(cs2.len(), 3);
        let ss = parse_sections(r#"{"sections":[{"title":"1절","brief":"핵심"}]}"#);
        assert_eq!(ss, vec![("1절".to_string(), "핵심".to_string())]);
        // 파서: JSON 아니면 빈 벡터.
        assert!(parse_chapters("그냥 텍스트").is_empty());
    }

    #[test]
    fn render_report_html_tables_latex_and_sanitizes() {
        let md = "# 제목\n\n| 단계 | 동력원 |\n| :--- | :--- |\n| 초반 | 공포 |\n\n\
                  공식: $\\text{강도} \\propto \\text{공포} \\times 0.5$ 이며 A $\\rightarrow$ B.\n\n\
                  <script>alert('x')</script>";
        let html = render_report_html(md);
        // 마크다운 구조가 HTML 태그로 렌더된다.
        assert!(html.contains("<h1>") && html.contains("제목"), "헤더 렌더: {html}");
        assert!(html.contains("<table>") && html.contains("<td>"), "테이블 렌더: {html}");
        // LaTeX는 유니코드 기호로 정리되고 구분자($)·\text{}는 사라진다.
        assert!(html.contains('∝') && html.contains('×') && html.contains('→'), "수식 기호: {html}");
        assert!(!html.contains('$') && !html.contains("\\text"), "수식 잡음 제거: {html}");
        assert!(html.contains("강도") && html.contains("공포"), "수식 내용 보존: {html}");
        // XSS 정화: script 태그는 제거된다.
        assert!(!html.contains("<script"), "스크립트 정화: {html}");
    }

    #[test]
    fn postprocess_parse_and_prompt() {
        // 정상 JSON: 요약·캐논·회수·모순 분리, 코드펜스 허용.
        let raw = "```json\n{\"summary\":\"서린이 등대에 도착했다.\",\"canon\":[\"등대는 외딴 섬에 있다\"],\
                   \"resolved\":[\"낡은 편지의 정체\"],\"contradictions\":[]}\n```";
        let pp = parse_postprocess(raw);
        assert_eq!(pp.summary, "서린이 등대에 도착했다.");
        assert_eq!(pp.canon, vec!["등대는 외딴 섬에 있다"]);
        assert_eq!(pp.resolved, vec!["낡은 편지의 정체"]);
        assert!(pp.contradictions.is_empty());
        // 평문(비JSON) → 그 평문을 요약으로(graceful).
        let pp2 = parse_postprocess("그냥 줄거리 요약 텍스트");
        assert_eq!(pp2.summary, "그냥 줄거리 요약 텍스트");
        assert!(pp2.canon.is_empty() && pp2.resolved.is_empty());
        // 다른 스키마 JSON(analysis_summary + 중첩 객체) → 대체 키에서 요약, 거대한 덩어리는 요약에 안 들어감.
        let weird = "```json\n{\"analysis_summary\":\"주인공이 변화한다.\",\"resolved_and_updated_canon\":{\"x\":\"y\"}}\n```";
        let pp3 = parse_postprocess(weird);
        assert_eq!(pp3.summary, "주인공이 변화한다.");
        assert!(!pp3.summary.contains("resolved_and_updated_canon"), "JSON 덩어리를 요약으로 쓰지 않음");
        // 요약 키가 전혀 없는 JSON → 요약 비움(덩어리 금지).
        let pp4 = parse_postprocess("{\"foo\":[1,2],\"bar\":\"baz\"}");
        assert_eq!(pp4.summary, "");
        // placeholder("없음") 배열 → 걸러져 빈 배열(모순 오탐 방지).
        let pp5 = parse_postprocess("{\"summary\":\"요약\",\"contradictions\":[\"없음\"],\"resolved\":[\"none\"]}");
        assert!(pp5.contradictions.is_empty() && pp5.resolved.is_empty(), "'없음'/'none'은 placeholder로 제거");
        // 프롬프트: 한국어 강제·모순 완화·기존 캐논·미회수 복선·스키마 명시.
        let (psys, pu) = build_postprocess_prompt(
            "본문...", &["주인공은 서린".to_string()], &["깨진 시계".to_string()],
        );
        assert!(psys.contains("summary") && psys.contains("canon") && psys.contains("contradictions"));
        assert!(psys.contains("한국어") && psys.contains("성장"), "한국어 강제·성장은 모순 아님");
        assert!(pu.contains("주인공은 서린") && pu.contains("깨진 시계"));
    }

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
    fn suggest_prompt_schema_and_context() {
        let ctx = SuggestCtx {
            kind_label: "소설", title: "등대", genre: "스릴러", logline: "등대지기의 비밀",
            synopsis: "외딴 섬에서 벌어지는 일", tone: "쓸쓸한", seed: "기억상실",
            existing: &["서린(주인공)".to_string()], directive: "적대자 위주로",
        };
        // 캐릭터: 객체 스키마 + 기존 항목(중복 금지)·아이디어·작가 지시가 유저 프롬프트에 포함
        let (sys, u) = build_suggest_prompt("character", &ctx);
        assert!(sys.contains("\"name\"") && sys.contains("\"voice\"") && sys.contains("중복"));
        assert!(u.contains("서린(주인공)") && u.contains("기억상실") && u.contains("쓸쓸한"));
        assert!(u.contains("적대자 위주로") && u.contains("작가 지시"));
        // 캐논: 문자열 배열 스키마
        let (csys, _) = build_suggest_prompt("canon", &ctx);
        assert!(csys.contains("items") && !csys.contains("\"name\""));
        // 복선: label 스키마
        let (tsys, _) = build_suggest_prompt("thread", &ctx);
        assert!(tsys.contains("복선") && tsys.contains("label"));
    }

    #[test]
    fn keywords_and_rag_block() {
        assert_eq!(keywords("서린과 노아의 첫 대화"), vec!["서린과", "노아의", "대화"]);
        let mut i = input();
        let rag = vec!["3절 재회: 서린과 노아가 항구에서 다시 만난다".to_string()];
        i.rag = &rag;
        let (_, user) = build_section_prompt(&i);
        assert!(user.contains("관련 절") && user.contains("항구에서 다시 만난다"));
    }

    #[test]
    fn quality_check_rules() {
        // 정상(다양한 문장 + brief 키워드 포함 — 반복 없음)
        let body = "서린은 절벽 위 등대로 천천히 올라갔다. 파도가 검은 바위를 거세게 두드렸다. \
            낡은 나무 계단이 발밑에서 삐걱거렸다. 희미한 등불이 바람에 흔들리고 있었다. \
            차가운 새벽 공기가 뺨을 스치고 지나갔다. 그는 멀리 잿빛 수평선을 오래 바라보았다. \
            짙은 안개가 서서히 걷히기 시작했다. 갈매기 한 마리가 길게 울며 날아올랐다. \
            녹슨 철문이 무겁게 열리며 소리를 냈다. 방 안에는 오래된 종이 냄새가 가득했다.";
        assert_eq!(quality_check(body, "서린 등대", "", 300), None);
        // 길이 부족
        assert_eq!(quality_check("짧다", "서린", "", 2000), Some("길이 부족"));
        // 주제 이탈(brief 키워드 미반영)
        let off = "전혀 다른 이야기. ".repeat(60);
        assert_eq!(quality_check(&off, "용가리트랜스포머", "", 200), Some("주제 이탈(brief 키워드 미반영)"));
        // 직전 절과 중복 과다(동일 문장 3개+)
        let dupe = "서린은 등대를 지켰다 매우 길게도 그렇게 적었다.\n".repeat(10);
        assert_eq!(quality_check(&dupe, "서린", &dupe, 200), Some("직전 절과 중복 과다"));
        // ④ 절 내 자기 반복(같은 12자+ 문장이 절 안에서 2회+)
        let selfrep = "이 문장은 충분히 길어서 열두 자가 넘는 문장이다.\n".repeat(8);
        assert_eq!(quality_check(&selfrep, "문장", "", 200), Some("절 내 문장 반복"));
        // ⑤ 표현 반복 과다(같은 3어절이 5회+; 문장은 서로 달라 ④는 피함)
        let mut phrase = String::new();
        for n in 0..6 {
            phrase.push_str(&format!("그는 빠르게 앞으로 달려서 멀리 도망쳤다 그리고 {n}번 크게 외쳤다. "));
        }
        assert_eq!(quality_check(&phrase, "도망쳤다", "", 200), Some("표현 반복 과다"));
    }

    #[test]
    fn cross_section_repetition_detected() {
        use std::collections::HashSet;
        let prior: HashSet<String> = ["민준은 입술을 깨물며 깊은 생각에 잠겼다 정말로",
            "이것은 마법이 아니라 물리 법칙의 계산이었다 분명히",
            "거대한 에너지가 주변 공간을 가득 메우고 있었다 역시"]
            .iter().map(|s| s.to_string()).collect();
        // 새 본문이 앞선 절 문장 3개를 그대로 반복 → 3 이상
        let content = "민준은 입술을 깨물며 깊은 생각에 잠겼다 정말로. 새로운 전개. \
            이것은 마법이 아니라 물리 법칙의 계산이었다 분명히. 또 다른 전개. \
            거대한 에너지가 주변 공간을 가득 메우고 있었다 역시.";
        assert_eq!(repeated_against_prior(content, &prior), 3);
        // 겹치지 않으면 0
        assert_eq!(repeated_against_prior("완전히 새로운 문장들로만 이루어진 본문이다.", &prior), 0);
    }

    #[test]
    fn characters_and_lore_injected_into_prompt() {
        let mut i = input();
        let chars = vec!["서린(주인공) — 성격 냉정; 말투 존댓말".to_string()];
        let lore = vec!["마력의 원천: 달빛".to_string()];
        i.characters = &chars;
        i.lore = &lore;
        let (_, user) = build_section_prompt(&i);
        assert!(user.contains("등장인물") && user.contains("서린(주인공)"));
        assert!(user.contains("세계관") && user.contains("마력의 원천: 달빛"));
    }

    #[test]
    fn open_threads_injected_into_prompt() {
        let mut i = input();
        let threads = vec!["서랍 속 낡은 편지의 정체".to_string()];
        i.open_threads = &threads;
        let (_, user) = build_section_prompt(&i);
        assert!(user.contains("아직 회수 안 된 복선"));
        assert!(user.contains("서랍 속 낡은 편지의 정체"));
    }

    #[test]
    fn prompt_includes_brief_and_target() {
        let i = input();
        let (sys, user) = build_section_prompt(&i);
        assert!(sys.contains("소설가"));
        assert!(sys.contains("3인칭"));
        assert!(user.contains("서린과 노아의 첫 대화"));
        assert!(user.contains("2000자"));
        // B-1 반복 억제 지시 포함
        assert!(sys.contains("다시 설명하지 말고") && sys.contains("어휘를 다양하게"));
        assert!(sys.contains("영어를 괄호로 병기하지"));
        // b1 강화: brief를 '반드시 다루고'로 못박고, 앞 절 반복 회피를 본문 지시에 명시
        assert!(user.contains("반드시 이 절의 핵심") && user.contains("앞 절의 문장·표현을 반복하지"));
    }

    #[test]
    fn canon_is_injected_verbatim() {
        let mut i = input();
        let canon = vec!["서린의 본명은 하라".to_string()];
        i.canon = &canon;
        let (_, user) = build_section_prompt(&i);
        assert!(user.contains("절대 지켜야 할 설정"));
        assert!(user.contains("서린의 본명은 하라"));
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

    #[test]
    fn parse_review_splits_body_and_note() {
        let (b, n) = parse_review("다듬은 본문입니다.\n[[수정메모]]\n반복 표현을 정리했습니다.");
        assert_eq!(b, "다듬은 본문입니다.");
        assert_eq!(n, "반복 표현을 정리했습니다.");
        // 구분자 없으면 전체가 본문, 메모는 빈 값.
        let (b2, n2) = parse_review("메모 없는 본문");
        assert_eq!(b2, "메모 없는 본문");
        assert!(n2.is_empty());
        // 구조화 JSON {revised, note}도 인식.
        let (b3, n3) = parse_review("```json\n{\"revised\":\"고친 본문\",\"note\":\"반복 제거\"}\n```");
        assert_eq!(b3, "고친 본문");
        assert_eq!(n3, "반복 제거");
    }

    #[test]
    fn sanitize_review_strips_meta_leak() {
        // 실제 망가진 출력 패턴: [핵심 변화]·*** 구분선·여러 버전·[선택지]·꼬리 채팅.
        // → 메타/꼬리 제거 후 '첫 번째 완결 버전' 하나만 남아야.
        let leaked = "**[핵심 변화]** 문장의 간결성을 높였습니다.\n\
            ***\n\
            낡은 나무 바닥을 닦는 소리가 텅 빈 매장에 울렸다. 그는 습관처럼 바닥을 닦았다. \
            주변 공기가 미묘하게 달라졌다. 그는 본능적으로 등을 곧게 세웠다.\n\
            ***\n\
            **[핵심 변화]** 심리 묘사를 강화했습니다.\n\
            ***\n\
            낡은 걸레가 나무 바닥과 마찰하는 소리. 그는 닦고 있었다. 두 번째 버전 본문.\n\
            ***\n\
            1. **[선택지 1]** 몰입감 강화 (추천)\n\
            2. **[선택지 2]** 내면 독백 강화\n\
            원하시는 톤을 말씀해주시면 반영해 드리겠습니다!";
        let clean = sanitize_review_body(leaked);
        assert!(clean.contains("낡은 나무 바닥을 닦는 소리"), "첫 버전 본문은 남음");
        assert!(clean.contains("등을 곧게 세웠다"));
        assert!(!clean.contains("두 번째 버전"), "둘째 버전은 버림");
        assert!(!clean.contains("[핵심 변화]") && !clean.contains("선택지") && !clean.contains("원하시는 톤") && !clean.contains("***"));
        // 정상 단일 본문은 그대로.
        let normal = "그는 문을 열었다. 빛이 쏟아졌다. 그녀가 천천히 돌아보며 미소를 지었다 그리고 말했다.";
        assert_eq!(sanitize_review_body(normal), normal);
    }

    #[test]
    fn build_review_prompt_includes_canon_and_original() {
        let canon = vec!["주인공 이름은 서린".to_string()];
        let (sys, user) = build_review_prompt(&ReviewInput {
            title: "1절",
            kind: "fiction",
            tone: "담담",
            pov: "3인칭",
            synopsis: "시놉",
            canon: &canon,
            characters: &[],
            lore: &[],
            outline: "지금까지 줄거리",
            prev_tail: "앞 절 끝",
            next_head: "다음 절 시작",
            content: "퇴고할 초고 본문",
            directive: "",
            canon_cap: 0,
            target_chars: 2000,
        });
        assert!(sys.contains("퇴고") && sys.contains("일관성"));
        assert!(user.contains("주인공 이름은 서린"), "캐논 포함");
        assert!(user.contains("퇴고할 초고 본문"), "원문 포함");
    }

    #[test]
    fn build_review_prompt_includes_author_directive() {
        let (sys, user) = build_review_prompt(&ReviewInput {
            title: "1절", kind: "fiction", tone: "", pov: "", synopsis: "",
            canon: &[], characters: &[], lore: &[], outline: "", prev_tail: "", next_head: "",
            content: "초고", directive: "대사를 줄이고 묘사 위주로", canon_cap: 0, target_chars: 0,
        });
        assert!(sys.contains("대사를 줄이고 묘사 위주로"), "시스템에 작가 지시 반영");
        assert!(user.contains("작가의 추가 지시"), "유저 프롬프트에 지시 블록");
        assert!(user.contains("대사를 줄이고 묘사 위주로"));
    }

    #[test]
    fn build_review_prompt_targets_repetition_and_glossing() {
        // B-4: 퇴고 관점에 재설명·반복 제거·어휘 다양화·영어 병기 정리가 명시되는지.
        let (sys, _) = build_review_prompt(&ReviewInput {
            title: "1절", kind: "fiction", tone: "", pov: "", synopsis: "",
            canon: &[], characters: &[], lore: &[], outline: "", prev_tail: "", next_head: "",
            content: "초고", directive: "", canon_cap: 0, target_chars: 0,
        });
        assert!(sys.contains("재설명") && sys.contains("어휘") && sys.contains("영어 병기"));
    }

    #[test]
    fn build_review_prompt_states_target_length() {
        // 목표 글자수가 있으면 프롬프트가 "최소 약 N자 이상"을 명시(축약 방지).
        let (sys, _) = build_review_prompt(&ReviewInput {
            title: "1절", kind: "fiction", tone: "", pov: "", synopsis: "",
            canon: &[], characters: &[], lore: &[], outline: "", prev_tail: "", next_head: "",
            content: "초고", directive: "", canon_cap: 0, target_chars: 2000,
        });
        assert!(sys.contains("2000자"), "목표 글자수 명시: {sys}");
        assert!(sys.contains("요약·축약하지"), "요약 금지 명시");
    }

    #[test]
    fn review_minimal_prompt_is_compact_and_keeps_directive() {
        // 최소 프롬프트: 컨텍스트 없이 본문만, 목표 분량·작가 지시·여러 버전 금지를 담는다.
        let (sys, user) = build_review_prompt_minimal("3절", "다듬을 본문입니다", "긴장감 ↑", 1500);
        assert!(sys.contains("1500자"), "목표 분량 포함");
        assert!(sys.contains("여러 버전") && sys.contains("선택지"), "여러 버전/선택지 금지 포함");
        assert!(sys.contains("긴장감 ↑"), "작가 지시 반영");
        assert!(user.contains("다듬을 본문입니다"), "본문 포함");
        // 컨텍스트(캐논·요약 라벨)가 없어 풍부 프롬프트보다 짧다.
        assert!(!user.contains("절대 지켜야 할 설정"), "컨텍스트 미포함");
    }
}
