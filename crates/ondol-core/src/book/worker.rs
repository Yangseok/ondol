//! 집필 백그라운드 워커 (D-070) — 잡 큐 처리(집필/퇴고), 품질 게이트, RAG, 임베딩.
//! `run()`이 10초 주기로 [`process_queue`]를 호출한다(advisory lock으로 1개 인스턴스만).

use crate::AppState;

use super::prompts::{parse_review, quality_issue_phrase, sanitize_review_body};
use crate::domain::writing::{assess, keywords, sentences, QualityIssue};
use super::*;

/// 워커 advisory lock 키(다중 인스턴스 중 1개만).
/// 배정: 727001 db::init · 727002 maintenance · 727005 여기 · 727006 reserve-admit (D-180).
const LOCK_BOOK_JOBS: i64 = 727_005;
/// 한 틱에 처리할 최대 섹션 수(LLM이 느려 틱이 과도하게 길지 않게).
const PER_TICK: usize = 3;
/// 섹션 생성 최대 재시도.
const MAX_ATTEMPTS: i64 = 3;
/// 한 프로젝트에서 최근 잡이 이만큼 연속 실패하면 자동 일시정지(LLM 낭비·과열 방지).
const AUTO_PAUSE_FAILS: i64 = 3;

/// 현재 노드 상태를 DB에서 읽어 진행 이벤트로 발신한다(베스트에포트 — 구독자 없으면 무시).
/// 단일 진실원(DB)에서 읽어 보내므로 보내는 쪽에서 상태를 직접 계산하지 않는다.
async fn emit_node(state: &AppState, project_id: i64, node_id: i64) {
    if let Ok((status, char_count)) =
        sqlx::query_as::<_, (String, i64)>("SELECT status, char_count FROM book_nodes WHERE id=$1")
            .bind(node_id)
            .fetch_one(&state.pool)
            .await
    {
        // 로컬 구독자에게 즉시, 다른 인스턴스에는 NOTIFY 로 (D-181) — 집필하는 인스턴스와
        // 화면이 붙은 인스턴스는 다를 수 있다.
        state
            .book_progress
            .publish(ProgressEvent { project_id, node_id, status, char_count });
    }
}

/// 다중 인스턴스 안전 진입점.
///
/// 세션 advisory lock 은 **잠근 커넥션을 붙잡고 있어야** 유지된다. 그런데 이 워커의 한 틱은
/// LLM 왕복(`AI_TIMEOUT_SECS`, 기본 300초)이 여러 번 들어가 **수 분**이 걸린다 —
/// 공유 풀(`DB_MAX_CONNECTIONS`, 기본 10)의 커넥션 하나가 그동안 요청 처리에서 빠진다.
/// 그래서 잠금은 **풀 밖의 전용 커넥션**으로 잡는다 (D-154).
///
/// 그 대신 커넥션을 여는 비용이 생기므로, **할 일이 있을 때만** 연다 — 대기 잡이 없는
/// 평시(대부분의 틱)에는 공유 풀로 짧은 조회 한 번만 하고 끝난다.
pub async fn process_queue(state: &AppState) -> anyhow::Result<()> {
    if !has_pending_work(state).await? {
        return Ok(());
    }
    // 풀 밖 커넥션(잠금 전용) — 이 함수가 끝나면 닫힌다.
    let mut conn = <sqlx::PgConnection as sqlx::Connection>::connect(&state.config.database_url).await?;
    let (got,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_lock($1)")
        .bind(LOCK_BOOK_JOBS)
        .fetch_one(&mut conn)
        .await?;
    if !got {
        return Ok(());
    }
    let result = run(state).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(LOCK_BOOK_JOBS)
        .execute(&mut conn)
        .await;
    result
}

/// 처리할 것이 있는가 — 대기 잡이거나, 이전 프로세스가 남긴 고아 상태.
/// 고아 회수는 대기 잡이 없어도 해야 하므로 함께 본다.
async fn has_pending_work(state: &AppState) -> anyhow::Result<bool> {
    let (yes,): (bool,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM book_jobs WHERE status IN ('pending','running'))
             OR EXISTS(SELECT 1 FROM book_nodes WHERE status IN ('generating','reviewing'))",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(yes)
}

async fn run(state: &AppState) -> anyhow::Result<()> {
    // 고아 상태 회수. **heartbeat 타임아웃 방식이 아니다** (D-156에서 문서·주석 정정):
    // advisory lock 을 쥔 채 진입했으므로 이 인스턴스가 유일한 처리자다 →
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

    // 목차 생성 잡(D-109) — 책 전체 구조를 만드는 가장 긴 LLM 호출이라 HTTP 요청에서
    // 잡 큐로 옮겼다. 절 잡보다 먼저(목차가 있어야 절이 있다), 틱당 1개만 처리한다.
    // 고르기와 선점이 한 문장이다 — 그 사이 "종료"가 거둬 간 잡으로는 모델을 부르지 않는다 (D-309).
    let ojob: Option<(i64, i64, i64, String)> = sqlx::query_as(
        r#"UPDATE book_jobs SET status='running', heartbeat_at=now(), attempts=attempts+1
            WHERE status='pending' AND id = (
                  SELECT j.id FROM book_jobs j
                  JOIN book_projects p ON p.id = j.project_id
                  WHERE j.status='pending' AND j.kind='outline' AND NOT p.paused
                  ORDER BY j.id LIMIT 1)
           RETURNING id, project_id, attempts, directive"#,
    )
    .fetch_optional(&state.pool)
    .await?;
    if let Some((job_id, project_id, attempts, directive)) = ojob {
        let params: OutlineGenParams = serde_json::from_str(&directive).unwrap_or_default();
        match generate_outline(state, job_id, project_id, &params).await {
            Ok(OutlineOutcome::ManuscriptChanged) => {
                tracing::warn!("[studio] 목차를 만드는 사이 저장된 글이 있어 바꾸지 않음(project {project_id})");
                // 문구 키를 남긴다 — 화면이 표시 언어로 바꾼다 (D-105).
                sqlx::query("UPDATE book_jobs SET status='failed', last_error=$2 WHERE id=$1")
                    .bind(job_id)
                    .bind(OUTLINE_MANUSCRIPT_CHANGED)
                    .execute(&state.pool)
                    .await?;
            }
            Ok(outcome) => {
                if outcome == OutlineOutcome::Stopped {
                    tracing::info!("[studio] 종료 뒤 도착한 목차(project {project_id}) — 버린다");
                }
                sqlx::query("UPDATE book_jobs SET status='done' WHERE id=$1")
                    .bind(job_id)
                    .execute(&state.pool)
                    .await?;
            }
            Err(e) => {
                tracing::warn!("[studio] 목차 생성 실패(project {project_id}): {e}");
                // 예산 소진은 재시도로 풀리지 않는다 — 즉시 실패 처리하고 프로젝트를 멈춘다 (D-149).
                let failed = pause_if_quota_exceeded(state, project_id, &e).await
                    || attempts >= MAX_ATTEMPTS;
                sqlx::query("UPDATE book_jobs SET status=$2, last_error=$3 WHERE id=$1")
                    .bind(job_id)
                    .bind(if failed { "failed" } else { "pending" })
                    .bind(head_chars(&e.to_string(), 500))
                    .execute(&state.pool)
                    .await?;
            }
        }
    }

    for _ in 0..PER_TICK {
        // paused 아닌 프로젝트의 다음 pending 잡 1개(집필=section, 퇴고=review).
        // 처리 순서는 잡 등록순(j.id)이 아니라 **현재 목차의 서사 순서**(order_index) —
        // 책은 앞→뒤로 이어 써야 하므로, 비우거나 실패해 재적재된 절도 항상 제 위치에서
        // 먼저 처리된다(등록순이면 큐 꼬리로 밀려 뒤 절이 빈 문맥 위에 쓰인다, D-106).
        let job: Option<(i64, i64, i64, i64, String, String, String)> = sqlx::query_as(
            r#"SELECT j.id, j.project_id, j.node_id, j.attempts, j.kind, j.directive, j.directive_origin
               FROM book_jobs j
               JOIN book_projects p ON p.id = j.project_id
               JOIN book_nodes n ON n.id = j.node_id
               WHERE j.status='pending' AND j.kind IN ('section','review') AND NOT p.paused
               ORDER BY j.project_id, n.order_index, j.id LIMIT 1"#,
        )
        .fetch_optional(&state.pool)
        .await?;
        let Some((job_id, project_id, node_id, attempts, kind, directive, directive_origin)) = job else {
            break;
        };
        let is_review = kind == "review";
        // 작업 시작을 노드 상태로 표시 + 실시간 푸시. 집필=generating("생성 중…"),
        // 퇴고=reviewing("퇴고 중…"). (집필 전이 누락 버그도 함께 해소됨.)
        match claim(&state.pool, job_id, node_id, is_review).await? {
            Claim::Taken => {}
            Claim::JobGone => continue,
            Claim::NodeMoved => {
                tracing::info!("[studio] 잡 {job_id} 건너뜀 — 절 {node_id} 가 이미 다른 상태다");
                continue;
            }
        }
        emit_node(state, project_id, node_id).await;

        let result = if is_review {
            process_review(state, job_id, project_id, node_id, &directive, &directive_origin).await
        } else {
            process_one(state, job_id, project_id, node_id).await
        };
        match result {
            Ok(outcome) => {
                sqlx::query("UPDATE book_jobs SET status='done' WHERE id=$1")
                    .bind(job_id)
                    .execute(&state.pool)
                    .await?;
                if outcome == StoreOutcome::Superseded {
                    // 본문만 바뀌고 상태는 작업 중인 채면 아무도 풀어 주지 않는다.
                    sqlx::query("UPDATE book_nodes SET status='drafted' WHERE id=$1 AND status=$2")
                        .bind(node_id)
                        .bind(working_status(is_review))
                        .execute(&state.pool)
                        .await?;
                }
                emit_node(state, project_id, node_id).await; // → "완료 N자"/"퇴고됨"/"검토 필요"
                if outcome == StoreOutcome::Superseded {
                    tracing::info!("[studio] 늦은 결과(node {node_id}) — 버전 이력에만 남겼다");
                } else if !is_review {
                    // 품질 게이트·연속성 모순으로 needs_review가 됐으면 정지 정책 적용(D-105).
                    pause_if_needs_review(state, project_id, node_id).await?;
                }
            }
            Err(e) => {
                tracing::warn!("{}(node {node_id}) 실패: {e}", if is_review { "퇴고" } else { "섹션 생성" });
                // 예산 소진이면 남은 잡 수백 개가 줄줄이 실패할 뿐이다 — 멈추고 내일 이어간다 (D-149).
                let failed = pause_if_quota_exceeded(state, project_id, &e).await
                    || attempts + 1 >= MAX_ATTEMPTS;
                let still_ours = sqlx::query(
                    "UPDATE book_jobs SET status=$2, last_error=$3 WHERE id=$1 AND status='running'",
                )
                .bind(job_id)
                .bind(if failed { "failed" } else { "pending" })
                .bind(e.to_string())
                .execute(&state.pool)
                .await?
                .rows_affected()
                    > 0;
                if !still_ours {
                    // "종료"가 잡을 거둬 간 뒤 도착한 실패 — 절 상태는 이미 사람 손에 있다.
                    continue;
                }
                if !failed {
                    // 다음 시도가 다시 선점할 수 있게 대기 상태로 돌린다(고아 회수와 같은 값).
                    sqlx::query("UPDATE book_nodes SET status=$2 WHERE id=$1 AND status=$3")
                        .bind(node_id)
                        .bind(if is_review { "drafted" } else { "pending" })
                        .bind(working_status(is_review))
                        .execute(&state.pool)
                        .await?;
                    emit_node(state, project_id, node_id).await;
                } else {
                    // 집필 실패→needs_review(재집필 대상). 퇴고 실패→drafted로 복귀(원문 보존).
                    let revert = if is_review { "drafted" } else { "needs_review" };
                    // 집필 실패 사유를 review_reason으로 남겨 프론트에서 보이게(D-105).
                    // key␟param 형태(D-093) — 표시 시점에 humanize가 언어별 문장으로 푼다.
                    let reason = if is_review {
                        String::new()
                    } else {
                        format!("st.rr.gen_failed\u{1f}{}", head_chars(&e.to_string(), 300))
                    };
                    sqlx::query("UPDATE book_nodes SET status=$2, review_reason=$3 WHERE id=$1 AND status=$4")
                        .bind(node_id)
                        .bind(revert)
                        .bind(&reason)
                        .bind(working_status(is_review))
                        .execute(&state.pool)
                        .await?;
                    emit_node(state, project_id, node_id).await;
                    pause_if_needs_review(state, project_id, node_id).await?;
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
                               AND n.status <> ALL($1))"#,
    )
    .bind(COMPLETE_STATUSES)
    .execute(&state.pool)
    .await?;
    Ok(())
}

/// 집필 문맥(롤링 요약·관련 절)에 넣을 수 있는 절인가 — `$param` 은 [`COMPLETE_STATUSES`].
///
/// 완성된 절에 더해 **사람 글은 상태와 무관하게** 넣는다. "이어가기"가 다시 쓰지 않아
/// `stale` 로 남는데(D-308), 빼면 뒤 절이 그 절의 내용을 모른 채 쓰인다.
fn usable_in_context(param: &str) -> String {
    format!("(n.status = ANY({param}) OR {HUMAN_TEXT_SQL})")
}

/// 잡이 절을 쥐고 있는 동안의 절 상태.
fn working_status(is_review: bool) -> &'static str {
    if is_review {
        "reviewing"
    } else {
        "generating"
    }
}

/// 잡과 절을 함께 선점한 결과.
enum Claim {
    Taken,
    /// 고르는 사이 잡이 사라졌다("종료").
    JobGone,
    /// 대기하는 사이 절이 바뀌어 할 일이 없어졌다 — 잡을 닫았다.
    NodeMoved,
}

/// 잡을 running 으로, 절을 작업 상태로 — **둘 다 되거나 둘 다 안 된다** (D-309).
///
/// 대기 중 사람이 고친 절(`drafted`)은 선점에 실패한다. 그 뒤 앞 절이 바뀌어 `stale` 이 됐어도
/// 사람 글이면 집지 않는다 — `pending` 은 사용자가 그 절을 콕 집어 재생성을 지시한 경우다.
async fn claim(
    pool: &sqlx::PgPool,
    job_id: i64,
    node_id: i64,
    is_review: bool,
) -> Result<Claim, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let job = sqlx::query(
        "UPDATE book_jobs SET status='running', heartbeat_at=now(), attempts=attempts+1
          WHERE id=$1 AND status='pending'",
    )
    .bind(job_id)
    .execute(&mut *tx)
    .await?;
    if job.rows_affected() == 0 {
        return Ok(Claim::JobGone);
    }
    let claimable = if is_review {
        "n.status IN ('drafted','approved')".to_string()
    } else {
        format!("(n.status='pending' OR (n.status IN ('stale','needs_review') AND NOT {HUMAN_TEXT_SQL}))")
    };
    let node = sqlx::query(&format!("UPDATE book_nodes n SET status=$2 WHERE n.id=$1 AND {claimable}"))
        .bind(node_id)
        .bind(working_status(is_review))
        .execute(&mut *tx)
        .await?;
    let taken = node.rows_affected() > 0;
    if !taken {
        sqlx::query("UPDATE book_jobs SET status='done' WHERE id=$1")
            .bind(job_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(if taken { Claim::Taken } else { Claim::NodeMoved })
}

/// AI 결과가 놓인 자리.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoreOutcome {
    /// 본문이 됐다.
    Stored,
    /// 잡이 종료됐거나 절이 다른 손으로 넘어갔다 — 버전 이력에만 남겼다.
    Superseded,
}

/// 집필·퇴고 결과 하나.
struct AiResult<'a> {
    content: &'a str,
    summary: &'a str,
    status: &'a str,
    review_reason: &'a str,
    /// 버전의 출처(`ai` | `ai_review`)와 사유.
    source: &'a str,
    reason: &'a str,
}

/// AI 결과를 저장한다 — **잡이 아직 running 이고, 절이 그 잡의 작업 상태이고, 시작할 때 읽은 판
/// 그대로일 때만** 본문이 된다 (D-309, D-313). 아니면 버전만 남긴다. `Superseded` 면 호출부는 후처리(캐논·복선·임베딩)를 하지 않는다.
async fn store_ai_result(
    pool: &sqlx::PgPool,
    job_id: i64,
    node_id: i64,
    base_version: i64,
    expect_status: &str,
    r: &AiResult<'_>,
) -> Result<StoreOutcome, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let stored = sqlx::query(
        "UPDATE book_nodes n
            SET content=$4, summary=$5, char_count=$6, status=$7, review_reason=$8, updated_at=now()
           FROM book_jobs j
          WHERE n.id=$1 AND j.id=$2 AND j.node_id=n.id AND j.status='running' AND n.status=$3
            AND n.content_version=$9",
    )
    .bind(node_id)
    .bind(job_id)
    .bind(expect_status)
    .bind(r.content)
    .bind(r.summary)
    .bind(r.content.chars().count() as i64)
    .bind(r.status)
    .bind(r.review_reason)
    .bind(base_version)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    sqlx::query(
        "INSERT INTO book_node_revisions (node_id, content, summary, source, reason) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(node_id)
    .bind(r.content)
    .bind(r.summary)
    .bind(r.source)
    .bind(if stored { r.reason } else { "st.rev.late" })
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(if stored { StoreOutcome::Stored } else { StoreOutcome::Superseded })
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
async fn process_one(
    state: &AppState,
    job_id: i64,
    project_id: i64,
    node_id: i64,
) -> anyhow::Result<StoreOutcome> {
    let node: (String, String, i64, i64, i64) = sqlx::query_as(
        "SELECT title, brief, target_chars, order_index, content_version FROM book_nodes WHERE id=$1",
    )
    .bind(node_id)
    .fetch_one(&state.pool)
    .await?;
    let (title, brief, target_chars, order_index, base_version) = node;
    let project: (String, String, String, String, String, String) = sqlx::query_as(
        "SELECT kind, tone, pov, synopsis, title, writing_lang FROM book_projects WHERE id=$1",
    )
    .bind(project_id)
    .fetch_one(&state.pool)
    .await?;
    let (kind, tone, pov, synopsis, _ptitle, wlang) = project;

    // D-072: 집필은 studio_writer(없으면 studio) 프리셋으로.
    let preset = studio_preset(state, "writer").await?;
    // D-149: 절 하나가 최대 4회 호출로 퍼지므로 예산은 호출 단위로 소유자에게 청구한다.
    let writer = super::owner_metered(
        state,
        project_id,
        crate::ai::writer_from_preset(&preset, &state.http, state.config.ai_timeout()),
    )
    .await;
    if !writer.is_enabled() {
        anyhow::bail!("writer 모델이 비활성(키/엔드포인트 미설정)");
    }

    // 캐논(불변 원문) — 항상 그대로 주입.
    let canon: Vec<String> =
        sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 AND status='approved' ORDER BY id")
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
    // 요약이 없는 절(사람이 고친 절 등)은 본문 발췌로 대신한다.
    let summaries: Vec<String> = sqlx::query_as::<_, (String, String)>(&format!(
        r#"SELECT n.summary, n.content FROM book_nodes n
           WHERE n.project_id=$1 AND n.kind='section' AND n.order_index < $2
             AND n.content <> '' AND {}
           ORDER BY n.order_index"#,
        usable_in_context("$3")
    ))
    .bind(project_id)
    .bind(order_index)
    .bind(COMPLETE_STATUSES)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(|(s, c)| summary_or_excerpt(&s, &c))
    .collect();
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
    let system = super::prompts::with_lang(system, &wlang); // D-094: 산출물 언어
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
    let issue_of =
        |c: &str| -> Option<QualityIssue> { assess(c, &brief, &prev_full, target_chars, &prior_sents) };

    // (a) 교정 재생성 (§E "실패 시 1회 자동 재시도"): needs_review로 넘기기 전에 집필 시점에 고친다.
    // 문제를 구체적으로 지목해 한 번만 다시 쓰게 한다(1회 상한 — 무한 루프·LLM 과열 방지).
    if let Some(reason) = issue_of(&content) {
        let fix_user = format!(
            "{user}\n\n[교정 요청] 직전 초안에 '{}' 문제가 있었습니다. \
             앞 절의 문장을 그대로 반복하지 말고, 반드시 이 절의 핵심(「{}」)을 본문에서 다루며 \
             완전히 새로운 문장으로 다시 써 주세요. 머리말·사족 없이 본문만 출력하세요.",
            quality_issue_phrase(reason),
            brief.trim()
        );
        if let Ok(retry) = writer.generate(&system, &fix_user, out_tokens).await {
            let retry = retry.trim();
            if !retry.is_empty() {
                tracing::debug!("교정 재생성(node {node_id}): {:?}", reason);
                content = retry.to_string();
            }
        }
    }

    // 후처리(요약 + 자동 캐논 승격 + 복선 회수 + 연속성 모순) — summarizer 1회 호출(§3.5/§5).
    // D-072: 요약은 studio_summarizer(없으면 studio) 프리셋으로. 미배정이면 집필 프리셋 재사용.
    let sum_preset = studio_preset(state, "summarizer").await.unwrap_or_else(|_| preset.clone());
    let summarizer = crate::ai::writer_from_preset(&sum_preset, &state.http, state.config.ai_timeout());
    let (pp, pp_failed) = if summarizer.is_enabled() {
        let (psys, puser) = build_postprocess_prompt(&content, &canon, &open_threads);
        let psys = super::prompts::with_lang(psys, &wlang); // D-094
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
        match summarizer.generate_json(&psys, &puser, pp_tokens, pp_schema).await {
            Ok(raw) => (parse_postprocess(&raw), false),
            // 호출 실패를 빈 결과로 뭉개면 요약·캐논 승격·모순 검사가 전부 생략된 채
            // drafted가 된다(요약은 후속 절의 연속성 컨텍스트) → needs_review로 강등 (D-101)
            Err(e) => {
                tracing::warn!("후처리 호출 실패(node {node_id}) — needs_review로 강등: {e}");
                (PostProcess { summary: String::new(), canon: vec![], resolved: vec![], contradictions: vec![] }, true)
            }
        }
    } else {
        // 요약기 미배정은 후처리 없이 운용하는 의도된 모드 — 강등하지 않는다
        (PostProcess { summary: String::new(), canon: vec![], resolved: vec![], contradictions: vec![] }, false)
    };
    let summary = pp.summary.clone();

    // 최종 상태: 후처리 호출 실패 → 연속성 모순(§3.5#3) → (교정 후에도 남은) 품질 문제 순.
    // 사유는 review_reason(key␟params, D-093)으로 함께 저장해 프론트에서 보이게 한다(D-105).
    let (status, review_reason) = if pp_failed {
        ("needs_review", "st.rr.pp_failed".to_string())
    } else if !pp.contradictions.is_empty() {
        tracing::info!("연속성 모순 needs_review(node {node_id}): {}", pp.contradictions.join(" / "));
        ("needs_review", format!("st.rr.contradiction\u{1f}{}", head_chars(&pp.contradictions.join(" / "), 300)))
    } else if let Some(reason) = issue_of(&content) {
        tracing::info!("품질 게이트 needs_review(node {node_id}): {:?}", reason);
        ("needs_review", format!("st.rr.quality\u{1f}@{}", reason.i18n_key()))
    } else {
        ("drafted", String::new())
    };

    let outcome = store_ai_result(
        &state.pool,
        job_id,
        node_id,
        base_version,
        working_status(false),
        &AiResult {
            content: &content,
            summary: &summary,
            status,
            review_reason: &review_reason,
            source: "ai",
            reason: "st.rev.written",
        },
    )
    .await?;
    if outcome == StoreOutcome::Superseded {
        return Ok(outcome);
    }

    // B-1 캐논 자동 승격: 새로 확정된 불변 사실을 book_canon 으로. 기존과 중복 제외.
    // **status='pending' 으로 저장한다** (D-158) — 모델이 뽑은 문장이 사람 검토 없이
    // "절대 지켜야 할 설정(불변)"으로 다음 집필에 주입되면, 잘못된 설정이 자기강화된다.
    // 작가가 바이블에서 승인해야 주입 대상이 된다(오탐은 그 자리에서 삭제).
    for fact in &pp.canon {
        let f = fact.trim();
        if f.is_empty() || canon.iter().any(|c| c.trim().eq_ignore_ascii_case(f)) {
            continue;
        }
        // 승격 실패는 집필을 막지 않되(best-effort) 침묵하지 않는다 — 바이블에서 누락 발견이 어렵다
        // 출처 절(node_id) 기록 — 완료 보존 초기화가 리셋 본문 출신 캐논만 걷어내게(D-106).
        if let Err(e) = sqlx::query("INSERT INTO book_canon (project_id, statement, source, locked, node_id, status) VALUES ($1,$2,'writing',false,$3,'pending')")
            .bind(project_id)
            .bind(f)
            .bind(node_id)
            .execute(&state.pool)
            .await
        {
            tracing::error!("[book] 캐논 승격 기록 실패(project {project_id}): {e}");
        }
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
                if let Err(e) = sqlx::query("UPDATE book_threads SET status='resolved', resolved_node=$2 WHERE id=$1")
                    .bind(tid)
                    .bind(node_id)
                    .execute(&state.pool)
                    .await
                {
                    tracing::error!("[book] 복선 회수 기록 실패(thread {tid}): {e}");
                }
            }
        }
    }

    // 임베딩 RAG가 켜진 환경(pgvector+embedder)이면 이 절의 임베딩을 적재(베스트에포트, §6 2차).
    store_embedding(state, project_id, node_id, &summary, &content).await;
    Ok(outcome)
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
    if let Some(v) = crate::ai::embed(&state.http, state.config.ai_timeout(), &ep.base_url, &ep.model, &ep.api_key, text).await {
        let lit = format!("[{}]", v.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(","));
        // 임베딩은 RAG 부가 기능(best-effort — §6 2차)이지만 실패는 로그로 드러낸다
        if let Err(e) = sqlx::query(&format!(
            "INSERT INTO book_embeddings (node_id, embedding) VALUES ($1, '{lit}'::vector)
             ON CONFLICT (node_id) DO UPDATE SET embedding=EXCLUDED.embedding"
        ))
        .bind(node_id)
        .execute(&state.pool)
        .await
        {
            tracing::error!("[book] 임베딩 저장 실패(node {node_id}): {e}");
        }
    }
}

/// 섹션 한 개 퇴고: 기존 본문을 입력으로 받아 일관성·연속성·반복·캐릭터·문체 관점으로 다듬는다.
/// 결과는 새 버전(source='ai_review', reason=수정메모)으로 보관하고 본문을 교체, 상태는 reviewed.
async fn process_review(
    state: &AppState,
    job_id: i64,
    project_id: i64,
    node_id: i64,
    directive: &str,
    // 지시문 출처 — 'model'이면 프롬프트에서 최우선 지시로 승격하지 않는다 (D-158).
    directive_origin: &str,
) -> anyhow::Result<StoreOutcome> {
    let (title, content, summary, order_index, target_chars, base_version): (String, String, String, i64, i64, i64) =
        sqlx::query_as(
            "SELECT title, content, summary, order_index, target_chars, content_version FROM book_nodes WHERE id=$1",
        )
        .bind(node_id)
        .fetch_one(&state.pool)
        .await?;
    if content.trim().is_empty() {
        anyhow::bail!("퇴고할 본문이 비어 있음");
    }
    let (pkind, tone, pov, synopsis, wlang): (String, String, String, String, String) =
        sqlx::query_as("SELECT kind, tone, pov, synopsis, writing_lang FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_one(&state.pool)
            .await?;

    // D-072: 퇴고는 집필과 같은 studio_writer(없으면 studio) 프리셋 사용.
    let preset = studio_preset(state, "writer").await?;
    let editor = super::owner_metered(
        state,
        project_id,
        crate::ai::writer_from_preset(&preset, &state.http, state.config.ai_timeout()),
    )
    .await; // D-149
    if !editor.is_enabled() {
        anyhow::bail!("writer(퇴고) 모델이 비활성(키/엔드포인트 미설정)");
    }

    // 캐논(불변 원문) + 전체 줄거리 요약(앞뒤 일관성) + 직전 꼬리/직후 머리(연속성).
    let canon: Vec<String> =
        sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 AND status='approved' ORDER BY id")
            .bind(project_id)
            .fetch_all(&state.pool)
            .await?;
    let summaries: Vec<String> = sqlx::query_as::<_, (String, String)>(
        "SELECT summary, content FROM book_nodes WHERE project_id=$1 AND kind='section' AND content<>'' ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(|(s, c)| summary_or_excerpt(&s, &c))
    .collect();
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
        directive_from_model: directive_origin == "model",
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
    let system = super::prompts::with_lang(system, &wlang); // D-094
    // 구조화 출력으로 {revised, note}를 강제 → 추론형 모델이 머리말·여러 버전·제목을 본문에
    // 쏟아내 발행본을 망가뜨리던 문제 차단. 미지원 백엔드는 일반 호출 폴백.
    let schema = serde_json::json!({
        "type": "object",
        "properties": {"revised": {"type": "string"}, "note": {"type": "string"}},
        "required": ["revised"]
    });
    let out_tokens = preset.max_tokens(); // D-071: 캡 제거(유저값), limit_output 꺼지면 writer가 생략
    let orig_len = content.chars().count() as i64;
    // 목표 분량(미지정이면 원문 길이 기준). 결과가 이 분량의 70% 미만이면 "충분치 않음"으로 본다.
    let want = if target_chars > 0 { target_chars } else { orig_len };
    // 퇴고는 분량을 지키는 일이다 — 이보다 길면 여러 안을 이어 붙인 것으로 본다.
    let max_chars = (orig_len.max(want) * 2) as usize;
    // 한 번의 (system,user) 호출 → 파싱·정화한 (본문, 메모, 거부 사유)를 돌려주는 헬퍼.
    let run = |sys: String, usr: String| {
        let editor = &editor;
        let schema = schema.clone();
        let wlang = &wlang;
        let content = &content;
        async move {
            let raw = editor.generate_json(&sys, &usr, out_tokens, schema).await?;
            let (body, note) = parse_review(&raw);
            // 안전망: 형식을 어겨 새어든 머리말·메모·여러 버전을 걷어낸다. 가려낼 수 없으면 거부한다.
            anyhow::Ok(match sanitize_review_body(&body, wlang, content, max_chars) {
                Ok(body) => (body, note, None),
                Err(why) => (String::new(), note, Some(why)),
            })
        }
    };

    // ① 풍부한 컨텍스트 프롬프트로 1차 시도.
    let (mut revised, mut note, mut refused) = run(system, user).await?;
    // ② 부족(빈 결과/과소 분량)하면 — 추론형 모델이 큰 프롬프트에서 JSON을 무시하고
    //    여러 버전 채팅을 뱉어 한 토막만 남는 경우 — 컨텍스트를 걷어낸 '최소 프롬프트'로 1회 재시도.
    //    (작은 프롬프트에선 같은 모델도 스키마를 잘 지킨다는 점을 이용.)
    if revised.is_empty() || (revised.chars().count() as i64) < want * 7 / 10 {
        let (msys, muser) = build_review_prompt_minimal(&title, &content, directive, target_chars);
        let msys = super::prompts::with_lang(msys, &wlang); // D-094
        if let Ok((r2, n2, why)) = run(msys, muser).await {
            refused = refused.or(why);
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
    if let (true, Some(why)) = (revised.is_empty(), refused) {
        anyhow::bail!("{why} — 원문 보존");
    }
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
    let note = if note.trim().is_empty() { "AI 퇴고".to_string() } else { note.trim().to_string() };

    // 직전 본문은 집필 시 이미 revision으로 보관됨. 퇴고본을 새 버전(ai_review)으로 추가.
    // 요약은 그대로 잇는다 — 퇴고는 사건·설정을 바꾸지 않는다(프롬프트 규칙).
    Ok(store_ai_result(
        &state.pool,
        job_id,
        node_id,
        base_version,
        working_status(true),
        &AiResult {
            content: revised,
            summary: &summary,
            status: "reviewed",
            review_reason: "",
            source: "ai_review",
            reason: &note,
        },
    )
    .await?)
}

/// 텍스트에서 2글자+ 키워드 추출(중복 제거 없이 순서 보존).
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
                if let Some(qvec) = crate::ai::embed(&state.http, state.config.ai_timeout(), &ep.base_url, &ep.model, &ep.api_key, brief).await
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
    let rows: Vec<(String, String, String)> = sqlx::query_as(&format!(
        r#"SELECT n.title, n.summary, n.content FROM book_nodes n
           WHERE n.project_id=$1 AND n.kind='section' AND n.order_index < $2
             AND n.content <> '' AND {}
           ORDER BY n.order_index"#,
        usable_in_context("$3")
    ))
    .bind(project_id)
    .bind(order_index)
    .bind(COMPLETE_STATUSES)
    .fetch_all(&state.pool)
    .await?;
    let mut scored: Vec<(usize, String)> = rows
        .into_iter()
        .filter_map(|(t, s, c)| {
            let s = summary_or_excerpt(&s, &c);
            let hay = format!("{t} {s}");
            let score = kws.iter().filter(|kw| hay.contains(kw.as_str())).count();
            if score > 0 {
                Some((score, format!("{}: {s}", t.trim())))
            } else {
                None
            }
        })
        .collect();
    scored.sort_by_key(|e| std::cmp::Reverse(e.0));
    Ok(scored.into_iter().take(k).map(|(_, s)| s).collect())
}

/// 품질 게이트(규칙 기반, §10). 통과면 None, 실패면 사유. ①길이 ②주제 이탈 ③직전 절 중복.
/// 문장 분리(마침표·물음표·느낌표·줄바꿈·구두점 기준), 트림된 것만.
/// 절이 needs_review로 끝났고 프로젝트가 pause_on_review(기본 켬)면 자동 일시정지(D-105).
/// 문제 절의 꼬리를 후속 절이 이어받아 연쇄 오염되기 전에, 사람 검토 시점에 큐를 멈춘다.
/// (재개는 대시보드 "이어가기/재개" — enqueue가 paused=false로 되돌린다.)
async fn pause_if_needs_review(
    state: &AppState,
    project_id: i64,
    node_id: i64,
) -> anyhow::Result<()> {
    let res = sqlx::query(
        "UPDATE book_projects p SET paused=true
         WHERE p.id=$1 AND p.pause_on_review AND NOT p.paused
           AND EXISTS (SELECT 1 FROM book_nodes n WHERE n.id=$2 AND n.status='needs_review')",
    )
    .bind(project_id)
    .bind(node_id)
    .execute(&state.pool)
    .await?;
    if res.rows_affected() > 0 {
        tracing::info!("검토 필요 절(node {node_id}) 발생 — 프로젝트 {project_id} 자동 일시정지(pause_on_review)");
    }
    Ok(())
}

/// AI 일일 예산 소진이면 프로젝트를 멈추고 `true`(= 재시도 없이 실패 확정)를 돌려준다 (D-149).
///
/// 예산은 재시도로 회복되지 않는다. 멈추지 않으면 큐에 남은 절 수백 개가 각각 3번씩
/// 실패하며 잡 테이블만 어지럽힌다 — 오늘치는 여기서 끝내고 내일 재개하는 편이 정직하다.
async fn pause_if_quota_exceeded(state: &AppState, project_id: i64, e: &anyhow::Error) -> bool {
    if !crate::ai::is_quota_exceeded(e) {
        return false;
    }
    let res = sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1 AND NOT paused")
        .bind(project_id)
        .execute(&state.pool)
        .await;
    match res {
        Ok(r) if r.rows_affected() > 0 => {
            tracing::warn!("AI 일일 한도 소진 — 프로젝트 {project_id} 자동 일시정지(D-149)");
        }
        Err(e) => tracing::error!("예산 소진 일시정지 실패(project {project_id}): {e}"),
        _ => {}
    }
    true
}
