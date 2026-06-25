//! AI 저작 스튜디오 집필 엔진 (D-070).
//!
//! 게시판과 무관한 독립 도메인. **섹션 1개 = 생성 1회**를 백그라운드 워커가 순차 처리한다.
//! 컨텍스트는 원문이 아니라 **캐논(불변 원문) + 롤링 요약 + 직전 꼬리 + brief**로 조립해
//! 책이 길어도 입력 토큰을 일정하게 유지한다(일관성 §3.5/§6).

use crate::handlers::studio::load_model_config;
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
/// running 잡이 이 시간(초) 넘게 heartbeat 없으면 죽은 것으로 보고 pending 복구.
const RECLAIM_SECS: i64 = 300;
/// 한 틱에 처리할 최대 섹션 수(LLM이 느려 틱이 과도하게 길지 않게).
const PER_TICK: usize = 3;
/// 섹션 생성 최대 재시도.
const MAX_ATTEMPTS: i64 = 3;
/// 한 프로젝트에서 최근 잡이 이만큼 연속 실패하면 자동 일시정지(LLM 낭비·과열 방지).
const AUTO_PAUSE_FAILS: i64 = 3;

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
    // 죽은 running 잡 복구(서버 재시작/모델 다운 — §E).
    sqlx::query(&format!(
        "UPDATE book_jobs SET status='pending' WHERE status='running' AND heartbeat_at < now() - interval '{RECLAIM_SECS} seconds'"
    ))
    .execute(&state.pool)
    .await?;

    for _ in 0..PER_TICK {
        // paused 아닌 프로젝트의 다음 pending 섹션 잡 1개.
        let job: Option<(i64, i64, i64, i64)> = sqlx::query_as(
            r#"SELECT j.id, j.project_id, j.node_id, j.attempts
               FROM book_jobs j JOIN book_projects p ON p.id = j.project_id
               WHERE j.status='pending' AND j.kind='section' AND NOT p.paused
               ORDER BY j.id LIMIT 1"#,
        )
        .fetch_optional(&state.pool)
        .await?;
        let Some((job_id, project_id, node_id, attempts)) = job else {
            break;
        };
        sqlx::query("UPDATE book_jobs SET status='running', heartbeat_at=now(), attempts=attempts+1 WHERE id=$1")
            .bind(job_id)
            .execute(&state.pool)
            .await?;
        // 집필 시작을 노드 상태로 표시(지금까지 누락 — pending인 채 돌다 완료로 점프했음).
        // 재집필 대상(needs_review 포함)도 generating으로 전이해 "생성 중…"이 보이게 한다.
        sqlx::query("UPDATE book_nodes SET status='generating' WHERE id=$1 AND status IN ('pending','stale','needs_review')")
            .bind(node_id)
            .execute(&state.pool)
            .await?;
        emit_node(state, project_id, node_id).await; // → "생성 중…" 실시간 푸시

        match process_one(state, project_id, node_id).await {
            Ok(()) => {
                sqlx::query("UPDATE book_jobs SET status='done' WHERE id=$1")
                    .bind(job_id)
                    .execute(&state.pool)
                    .await?;
                emit_node(state, project_id, node_id).await; // → "완료 N자" 또는 "검토 필요"
            }
            Err(e) => {
                eprintln!("[book] 섹션 생성 실패(node {node_id}): {e}");
                let failed = attempts + 1 >= MAX_ATTEMPTS;
                sqlx::query("UPDATE book_jobs SET status=$2, last_error=$3 WHERE id=$1")
                    .bind(job_id)
                    .bind(if failed { "failed" } else { "pending" })
                    .bind(e.to_string())
                    .execute(&state.pool)
                    .await?;
                if failed {
                    sqlx::query("UPDATE book_nodes SET status='needs_review' WHERE id=$1")
                        .bind(node_id)
                        .execute(&state.pool)
                        .await?;
                    emit_node(state, project_id, node_id).await; // → "검토 필요" 실시간 푸시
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
                        eprintln!("[book] 연속 실패로 프로젝트 {project_id} 자동 일시정지");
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
                               AND n.status NOT IN ('drafted','approved'))"#,
    )
    .execute(&state.pool)
    .await?;
    Ok(())
}

/// 섹션 한 개 생성: 컨텍스트 조립 → writer 생성 → 요약 갱신 → drafted + revision.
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

    let wcfg = load_model_config(state, project_id, "writer").await?;
    let scfg = load_model_config(state, project_id, "summarizer").await?;
    let writer = crate::ai::writer_from(&wcfg.provider, &wcfg.model, &wcfg.base_url, &wcfg.api_key_env);
    if !writer.is_enabled() {
        anyhow::bail!("writer 모델이 비활성(키/엔드포인트 미설정)");
    }

    // 캐논(불변 원문) — 항상 그대로 주입.
    let canon: Vec<String> =
        sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 ORDER BY id")
            .bind(project_id)
            .fetch_all(&state.pool)
            .await?;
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
    let rolling = join_budget(&summaries, wcfg.summary_budget.max(500) as usize);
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
    let prev_tail = prev.map(|c| tail_chars(&c, 600)).unwrap_or_default();

    let input = SectionInput {
        title: &title,
        kind: &kind,
        tone: &tone,
        pov: &pov,
        synopsis: &synopsis,
        canon: &canon,
        rolling_summary: &rolling,
        prev_tail: &prev_tail,
        brief: &brief,
        target_chars,
    };
    let (system, user) = build_section_prompt(&input);
    let content =
        writer.generate(&system, &user, wcfg.output_tokens.clamp(500, 8192) as u32).await?;
    let content = content.trim().to_string();
    if content.is_empty() {
        anyhow::bail!("빈 본문이 생성됨");
    }
    let cc = content.chars().count() as i64;

    // 요약(롤링용) — summarizer로. 실패해도 본문은 유지(요약만 비움).
    let summarizer = crate::ai::writer_from(&scfg.provider, &scfg.model, &scfg.base_url, &scfg.api_key_env);
    let summary = if summarizer.is_enabled() {
        summarizer
            .generate(
                "다음 글을 인물·사건 중심으로 3~4문장으로 요약하세요. 요약만 출력.",
                &content,
                400,
            )
            .await
            .unwrap_or_default()
            .trim()
            .to_string()
    } else {
        String::new()
    };
    // 너무 짧으면 검토 필요로(품질 게이트 1차).
    let status = if cc < (target_chars / 2).max(200) { "needs_review" } else { "drafted" };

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

/// 섹션 생성 프롬프트 입력(컨텍스트 조립용 — 순수 함수로 분리해 테스트).
pub struct SectionInput<'a> {
    pub title: &'a str,
    pub kind: &'a str,
    pub tone: &'a str,
    pub pov: &'a str,
    pub synopsis: &'a str,
    pub canon: &'a [String],
    pub rolling_summary: &'a str,
    pub prev_tail: &'a str,
    pub brief: &'a str,
    pub target_chars: i64,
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

    let mut u = String::new();
    if !i.synopsis.trim().is_empty() {
        u.push_str(&format!("[작품 시놉시스]\n{}\n\n", i.synopsis.trim()));
    }
    if !i.canon.is_empty() {
        u.push_str("[절대 지켜야 할 설정(불변)]\n");
        for c in i.canon {
            u.push_str(&format!("- {}\n", c.trim()));
        }
        u.push('\n');
    }
    if !i.rolling_summary.trim().is_empty() {
        u.push_str(&format!("[지금까지의 줄거리]\n{}\n\n", i.rolling_summary.trim()));
    }
    if !i.prev_tail.trim().is_empty() {
        u.push_str(&format!("[직전 단락(이어서 자연스럽게)]\n{}\n\n", i.prev_tail.trim()));
    }
    u.push_str(&format!(
        "[이번 절: {}]\n{}\n\n위 맥락에 모순 없이 이어서, 이 절을 약 {}자 분량으로 써 주세요.",
        i.title.trim(),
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
            rolling_summary: "",
            prev_tail: "",
            brief: "서린과 노아의 첫 대화",
            target_chars: 2000,
        }
    }

    #[test]
    fn prompt_includes_brief_and_target() {
        let i = input();
        let (sys, user) = build_section_prompt(&i);
        assert!(sys.contains("소설가"));
        assert!(sys.contains("3인칭"));
        assert!(user.contains("서린과 노아의 첫 대화"));
        assert!(user.contains("2000자"));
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
}
