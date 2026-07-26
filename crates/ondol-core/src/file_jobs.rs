//! 파일 삭제 잡큐 (D-065).
//!
//! 게시판 삭제(단건/일괄)는 DB 행을 FK CASCADE로 즉시 지우지만, 디스크의 첨부파일과
//! 에디터 본문 이미지는 그대로 남아 고아가 된다. 그래서 삭제 직전에 해당 파일 경로를
//! [`enqueue_for_boards`]로 `file_delete_jobs`에 적재하고, 백그라운드 워커
//! [`process_queue`]가 비동기로 실제 파일을 지운다(대량 첨부도 요청을 막지 않음).
//!
//! - `kind='attachment'`: 글과 1:1(`attachments.post_id`)이라 무조건 삭제한다.
//! - `kind='editor'`: 본문 URL로만 연결되고 복사로 공유될 수 있어, 워커가 어떤 본문에서도
//!   참조되지 않을 때만 삭제한다(공유 이미지 보호 — D-028 고아 판정과 동일 기준).

use crate::AppState;

/// 워커 advisory lock 키 (D-025) — 다중 인스턴스 중 1개만 처리.
const LOCK_FILE_JOBS: i64 = 727_004;

/// 한 주기에 처리할 최대 건수(대량 삭제 시 여러 주기에 나눠 처리).
const BATCH: i64 = 200;

/// 이 횟수만큼 실패하면 데드레터(`status='failed'`)로 내린다 (D-150).
/// 30초 주기 × 5회 ≈ 2분 — 일시적 장애(마운트 재연결)는 넘기고, 영구 실패는 창을 비운다.
const MAX_ATTEMPTS: i64 = 5;

/// 게시판 삭제 직전 호출 — 대상 게시판들의 첨부파일·에디터 이미지 경로를 잡큐에 적재한다.
/// 반드시 게시판(=글) 삭제 **이전**에 호출해야 한다(CASCADE로 행이 사라지기 전에 수집).
pub async fn enqueue_for_boards(
    pool: &sqlx::PgPool,
    board_ids: &[i64],
) -> anyhow::Result<()> {
    if board_ids.is_empty() {
        return Ok(());
    }
    // 첨부파일: 글과 1:1 → 무조건 삭제 대상.
    sqlx::query(
        r#"INSERT INTO file_delete_jobs (stored_name, kind)
           SELECT a.stored_name, 'attachment'
           FROM attachments a JOIN posts p ON p.id = a.post_id
           WHERE p.board_id = ANY($1)"#,
    )
    .bind(board_ids)
    .execute(pool)
    .await?;
    // 에디터 본문 이미지: 이 게시판 글 본문에서 참조된 것들(중복 제거). 실제 삭제 여부는
    // 워커가 "어디서도 참조 안 됨"을 재확인해 결정한다(공유 이미지 보호).
    sqlx::query(
        r#"INSERT INTO file_delete_jobs (stored_name, kind)
           SELECT DISTINCT e.stored_name, 'editor'
           FROM editor_images e
           WHERE EXISTS (
               SELECT 1 FROM posts p
               WHERE p.board_id = ANY($1) AND p.content LIKE '%' || e.stored_name || '%'
           )"#,
    )
    .bind(board_ids)
    .execute(pool)
    .await?;
    Ok(())
}

/// 다중 인스턴스 안전 진입점: advisory lock을 잡은 인스턴스만 처리한다.
pub async fn process_queue(state: &AppState) -> anyhow::Result<()> {
    let mut conn = state.pool.acquire().await?;
    let (got,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_lock($1)")
        .bind(LOCK_FILE_JOBS)
        .fetch_one(&mut *conn)
        .await?;
    if !got {
        return Ok(());
    }
    let result = run(state).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(LOCK_FILE_JOBS)
        .execute(&mut *conn)
        .await;
    result
}

/// 대기 중인 파일 삭제 잡을 한 배치 처리한다.
pub async fn run(state: &AppState) -> anyhow::Result<()> {
    let jobs: Vec<(i64, String, String, i64)> = sqlx::query_as(
        "SELECT id, stored_name, kind, attempts FROM file_delete_jobs
         WHERE status = 'pending' ORDER BY id LIMIT $1",
    )
    .bind(BATCH)
    .fetch_all(&state.pool)
    .await?;
    if jobs.is_empty() {
        return Ok(());
    }
    let mut removed = 0usize;
    for (id, stored, kind, attempts) in &jobs {
        if kind == "editor" {
            // 공유 이미지 보호: 어떤 본문(글/페이지/팝업)에서도 참조되면 파일을 남긴다(D-028 기준).
            let (referenced,): (bool,) = sqlx::query_as(
                r#"SELECT EXISTS (SELECT 1 FROM posts  p WHERE p.content LIKE '%' || $1 || '%')
                       OR EXISTS (SELECT 1 FROM pages  g WHERE g.content LIKE '%' || $1 || '%')
                       OR EXISTS (SELECT 1 FROM popups o WHERE o.content LIKE '%' || $1 || '%')"#,
            )
            .bind(stored)
            .fetch_one(&state.pool)
            .await?;
            if !referenced {
                // 삭제 실패(FileStore는 NotFound를 성공 처리 — Err는 진짜 실패, D-082) 시
                // 잡을 남겨 다음 주기에 재시도한다. 지우고 잊으면 파일이 영구 고아가 된다 (D-101).
                if let Err(e) = state.files.delete(stored).await {
                    mark_failure(state, *id, *attempts, stored, &e.to_string()).await;
                    continue;
                }
                // 추적 행도 정리(고아 정리 스케줄러와 중복 삭제돼도 무해).
                sqlx::query("DELETE FROM editor_images WHERE stored_name = $1")
                    .bind(stored)
                    .execute(&state.pool)
                    .await?;
                removed += 1;
            }
        } else {
            // 첨부파일: 무조건 삭제(이미 없으면 성공 — NotFound는 스토어가 흡수).
            if let Err(e) = state.files.delete(stored).await {
                mark_failure(state, *id, *attempts, stored, &e.to_string()).await;
                continue;
            }
            removed += 1;
        }
        sqlx::query("DELETE FROM file_delete_jobs WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    if removed > 0 {
        tracing::info!("[file-jobs] 파일 {removed}건 삭제");
    }
    Ok(())
}

/// 삭제 실패를 기록한다 — 시도 횟수를 올리고, 상한을 넘으면 데드레터로 내린다 (D-150).
///
/// 지우고 잊으면 파일이 영구 고아가 되므로 잡은 남기되(D-101), 영원히 남기면 낮은 id 의
/// 실패 잡이 배치 창을 점유해 **뒤의 정상 잡이 전부 굶는다**. 둘 사이의 타협이 상한이다.
async fn mark_failure(state: &AppState, id: i64, attempts: i64, stored: &str, err: &str) {
    let dead = attempts + 1 >= MAX_ATTEMPTS;
    if dead {
        // 사람이 봐야 하는 상태 — 데드레터는 조용히 쌓이면 존재를 잊는다.
        tracing::error!(
            "[file-jobs] 파일 삭제 {MAX_ATTEMPTS}회 실패 — 데드레터로 이동({stored}): {err}"
        );
    } else {
        tracing::warn!("[file-jobs] 파일 삭제 실패({stored}, {}회차) — 다음 주기 재시도: {err}", attempts + 1);
    }
    if let Err(e) = sqlx::query(
        "UPDATE file_delete_jobs SET attempts = attempts + 1, last_error = $2, status = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(err.chars().take(500).collect::<String>())
    .bind(if dead { "failed" } else { "pending" })
    .execute(&state.pool)
    .await
    {
        // 실패 기록 자체가 실패해도 삭제 시도는 계속돼야 한다(다음 주기 재시도).
        tracing::error!("[file-jobs] 실패 기록 갱신 실패(job {id}): {e}");
    }
}
