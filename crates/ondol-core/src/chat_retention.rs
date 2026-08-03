//! 채팅 메시지 보존 워커 (§11-6, D-205) — `site_settings`(`chat_retention_days`/
//! `chat_retention_mode`)를 읽어 오래된 메시지를 지우거나 익명화한다.
//!
//! 기본은 `chat_retention_days = 0`(무제한) — 뼈대는 켜지 않는 한 아무것도 지우지 않는다
//! (D-026). 관리자가 켜면 한 주기에 한 배치만 처리하고(대량 삭제가 다른 쿼리를 굶기지
//! 않게), 나머지는 다음 주기가 이어받는다 — `file_jobs::run`과 같은 골격이다.

use crate::AppState;

/// 다중 인스턴스 중 1개만 실행 (D-025 계열). 727_001 db::init · 727_002 maintenance ·
/// 727_005 book · 727_006 reserve-admit 이 이미 쓰고 있다 — 727_003/004(mail/file-jobs)는
/// D-180 이후 SKIP LOCKED 로 옮겨가 비어 있지만, 키가 겹치면 서로를 막으므로 재사용하지 않는다.
const LOCK_CHAT_RETENTION: i64 = 727_007;

/// 한 주기에 처리할 최대 메시지 수 — 대량 보존 대상이 있어도 한 번에 몰아치지 않는다.
const BATCH: i64 = 500;

/// 다중 인스턴스 안전 진입점 — `maintenance::run_locked`과 같은 골격.
pub async fn run_locked(state: &AppState) -> anyhow::Result<()> {
    let mut conn = state.pool.acquire().await?;
    let (got,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_lock($1)")
        .bind(LOCK_CHAT_RETENTION)
        .fetch_one(&mut *conn)
        .await?;
    if !got {
        return Ok(()); // 다른 인스턴스가 실행 중 — 이번 주기는 건너뜀
    }
    let result = run(state).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(LOCK_CHAT_RETENTION)
        .execute(&mut *conn)
        .await;
    result
}

async fn setting_i64(state: &AppState, key: &str, default: i64) -> i64 {
    crate::handlers::setting_value(state, key, &default.to_string())
        .await
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// 한 배치 처리. 전역 보존일수만 본다 — 대화별 상한(`domain::chat::effective_retention_days`
/// 의 두 번째 축)은 아직 그 값을 설정할 화면·API 가 없어 항상 `None`이다. 함수를 미리 그
/// 모양으로 둔 이유는 화면(`rules.ts::effectiveRetentionDays`)과 계산이 갈리지 않게 —
/// 나중에 대화별 설정이 생기면 이 한 줄만 바뀐다.
pub async fn run(state: &AppState) -> anyhow::Result<()> {
    let days = setting_i64(state, "chat_retention_days", 0).await;
    let effective = crate::domain::chat::effective_retention_days(days, None);
    if effective <= 0 {
        return Ok(()); // 무제한 — 아무 일도 하지 않는다.
    }
    let mode = crate::domain::chat::RetentionMode::parse(
        &crate::handlers::setting_value(state, "chat_retention_mode", "anonymize")
            .await
            .unwrap_or_default(),
    );
    match mode {
        crate::domain::chat::RetentionMode::Hard => hard_delete_batch(state, effective).await,
        crate::domain::chat::RetentionMode::Anonymize => anonymize_batch(state, effective).await,
    }
}

/// `hard`: 첨부를 파일 삭제 잡큐(D-065)에 먼저 적재한 뒤 행을 지운다 — CASCADE로 먼저
/// 지우면 경로를 알 방법이 사라져 디스크에 고아 파일이 남는다(D-101과 같은 이유).
async fn hard_delete_batch(state: &AppState, days: i64) -> anyhow::Result<()> {
    let ids: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM chat_messages WHERE created_at < now() - ($1 || ' days')::interval
         ORDER BY id LIMIT $2",
    )
    .bind(days.to_string())
    .bind(BATCH)
    .fetch_all(&state.pool)
    .await?;
    if ids.is_empty() {
        return Ok(());
    }
    let ids: Vec<i64> = ids.into_iter().map(|(id,)| id).collect();

    // 첨부 경로는 `/uploads/{stored}` 로 저장돼 있다 — FileStore.delete()는 `stored` 만 받는다.
    let paths: Vec<(String,)> = sqlx::query_as("SELECT path FROM chat_attachments WHERE message_id = ANY($1)")
        .bind(&ids)
        .fetch_all(&state.pool)
        .await?;
    for (path,) in &paths {
        let stored = path.strip_prefix("/uploads/").unwrap_or(path);
        sqlx::query("INSERT INTO file_delete_jobs (stored_name, kind) VALUES ($1, 'attachment')")
            .bind(stored)
            .execute(&state.pool)
            .await?;
    }

    sqlx::query("DELETE FROM chat_messages WHERE id = ANY($1)")
        .bind(&ids)
        .execute(&state.pool)
        .await?;
    tracing::info!(target: "ondol_core::worker", "[chat-retention] hard 삭제 {}건(첨부 {}건 잡큐 적재)", ids.len(), paths.len());
    Ok(())
}

/// `anonymize`: 본문만 비운다(시각·발신자는 남긴다, D-193). `content <> ''` 조건이 이미
/// 처리한 행을 다음 주기에 다시 고르지 않게 하는 자연스러운 재처리 방지책이다.
async fn anonymize_batch(state: &AppState, days: i64) -> anyhow::Result<()> {
    let ids: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM chat_messages
         WHERE content <> '' AND created_at < now() - ($1 || ' days')::interval
         ORDER BY id LIMIT $2",
    )
    .bind(days.to_string())
    .bind(BATCH)
    .fetch_all(&state.pool)
    .await?;
    if ids.is_empty() {
        return Ok(());
    }
    let ids: Vec<i64> = ids.into_iter().map(|(id,)| id).collect();
    sqlx::query("UPDATE chat_messages SET content = '' WHERE id = ANY($1)")
        .bind(&ids)
        .execute(&state.pool)
        .await?;
    tracing::info!(target: "ondol_core::worker", "[chat-retention] anonymize {}건", ids.len());
    Ok(())
}
