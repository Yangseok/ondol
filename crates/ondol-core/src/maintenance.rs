//! 백그라운드 유지보수 스케줄러 (D-023): 1시간 주기로 실행
//! - 휴면회원 처리: 마지막 로그인 후 dormant_days 경과 시 is_dormant
//! - 탈퇴 유예: deleted_at 후 withdraw_grace_days 경과 시 영구 삭제 (글/댓글 포함)
//! - 만료된 비밀번호 재설정/이메일 인증 토큰 정리

use crate::AppState;

/// 스케줄러 advisory lock 키 (D-025) — 다중 인스턴스 중 1개만 실행
const LOCK_MAINTENANCE: i64 = 727_002;

/// 다중 인스턴스 안전 진입점: pg_try_advisory_lock을 잡은 인스턴스만 run()을 수행한다.
/// advisory lock은 커넥션(세션) 단위이므로 잠금/해제를 같은 커넥션에서 수행해야 한다.
/// 사이트 전용 hourly 훅(D-031)도 같은 잠금 안에서 이어서 실행한다.
pub async fn run_locked<S: crate::SiteHooks>(state: &AppState, site: &S) -> anyhow::Result<()> {
    let mut conn = state.pool.acquire().await?;
    let (got,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_lock($1)")
        .bind(LOCK_MAINTENANCE)
        .fetch_one(&mut *conn)
        .await?;
    if !got {
        return Ok(()); // 다른 인스턴스가 실행 중 — 이번 주기는 건너뜀
    }
    let result = match run(state).await {
        Ok(()) => site.hourly(state).await,
        Err(e) => Err(e),
    };
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(LOCK_MAINTENANCE)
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

pub async fn run(state: &AppState) -> anyhow::Result<()> {
    // 1. 휴면회원 (0 = 비활성)
    let dormant_days = setting_i64(state, "dormant_days", 365).await;
    if dormant_days > 0 {
        sqlx::query(
            r#"UPDATE users SET is_dormant = TRUE
               WHERE NOT is_admin AND NOT is_dormant AND deleted_at IS NULL
                 AND last_login_at IS NOT NULL
                 AND last_login_at < now() - ($1 || ' days')::interval"#,
        )
        .bind(dormant_days.to_string())
        .execute(&state.pool)
        .await?;
    }

    // 2. 탈퇴 유예 만료 → 영구 삭제 (첨부파일 디스크 정리 후 CASCADE 삭제)
    let grace_days = setting_i64(state, "withdraw_grace_days", 7).await;
    let expired: Vec<(i64,)> = sqlx::query_as(
        r#"SELECT id FROM users
           WHERE deleted_at IS NOT NULL
             AND deleted_at < now() - ($1 || ' days')::interval"#,
    )
    .bind(grace_days.max(0).to_string())
    .fetch_all(&state.pool)
    .await?;
    for (uid,) in &expired {
        // 첨부파일은 직접 지우지 않고 파일 삭제 잡큐(D-065)에 적재 — 실패 시 재시도가 보장되는
        // 단일 삭제 경로를 재사용한다(직접 삭제 + 무시는 일시 오류 때 영구 고아를 남김, D-101).
        // 회원 삭제(CASCADE)로 행이 사라지기 전에 적재해야 한다.
        sqlx::query(
            r#"INSERT INTO file_delete_jobs (stored_name, kind)
               SELECT a.stored_name, 'attachment' FROM attachments a
               JOIN posts p ON p.id = a.post_id WHERE p.user_id = $1"#,
        )
        .bind(uid)
        .execute(&state.pool)
        .await?;
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(uid)
            .execute(&state.pool)
            .await?;
    }
    if !expired.is_empty() {
        tracing::info!("[maintenance] 탈퇴 유예 만료 회원 {}명 영구 삭제", expired.len());
    }

    // 3. 만료 토큰 정리
    sqlx::query("DELETE FROM password_resets WHERE expires_at < now() OR used")
        .execute(&state.pool)
        .await?;
    sqlx::query("DELETE FROM email_tokens WHERE expires_at < now() OR used")
        .execute(&state.pool)
        .await?;

    // 4. 에디터 고아 이미지 정리 (D-028): 업로드 후 24시간이 지났는데
    //    어떤 본문(글/페이지/팝업)에서도 참조되지 않으면 파일과 추적 행을 삭제.
    //    본문 LIKE 검색이 진실의 원천이므로 글 수정·삭제·복사 어떤 경로로 참조가
    //    사라져도(또는 복사로 늘어나도) 별도 연동 코드 없이 정확하다.
    let orphans: Vec<(i64, String)> = sqlx::query_as(
        r#"SELECT e.id, e.stored_name FROM editor_images e
           WHERE e.created_at < now() - interval '24 hours'
             AND NOT EXISTS (SELECT 1 FROM posts  p WHERE p.content LIKE '%' || e.stored_name || '%')
             AND NOT EXISTS (SELECT 1 FROM pages  g WHERE g.content LIKE '%' || e.stored_name || '%')
             AND NOT EXISTS (SELECT 1 FROM popups o WHERE o.content LIKE '%' || e.stored_name || '%')"#,
    )
    .fetch_all(&state.pool)
    .await?;
    for (id, stored) in &orphans {
        // 삭제 실패 시 추적 행을 남겨 다음 주기(1시간)에 재시도 — 행까지 지우면 영구 고아 (D-101)
        if let Err(e) = state.files.delete(stored).await {
            tracing::error!("[maintenance] 고아 이미지 삭제 실패({stored}) — 다음 주기 재시도: {e}");
            continue;
        }
        sqlx::query("DELETE FROM editor_images WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    if !orphans.is_empty() {
        tracing::info!("[maintenance] 에디터 고아 이미지 {}건 정리", orphans.len());
    }
    Ok(())
}
