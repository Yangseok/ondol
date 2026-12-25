//! 백그라운드 유지보수 스케줄러 (D-023): 1시간 주기로 실행
//! - 휴면회원 처리: 마지막 로그인 후 dormant_days 경과 시 is_dormant
//! - 탈퇴 유예: deleted_at 후 withdraw_grace_days 경과 시 영구 삭제 (글/댓글 포함)
//! - 만료된 비밀번호 재설정/이메일 인증 토큰 정리

use crate::AppState;

/// 스케줄러 advisory lock 키 (D-025) — 다중 인스턴스 중 1개만 실행
const LOCK_MAINTENANCE: i64 = 727_002;
/// 사이트의 분 단위 작업 (D-329). 배정 목록은 `book/worker.rs`.
const LOCK_SITE_MINUTELY: i64 = 727_009;
/// 사이트의 분 단위 훅에 주는 시간 — 다음 분이 오기 전에 끝을 낸다 (D-330).
const SITE_MINUTELY_LIMIT: std::time::Duration = std::time::Duration::from_secs(40);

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

/// 사이트의 분 단위 훅을 부른다 (D-329). 동시에 둘이 돌지는 않지만, 인스턴스마다 분의 시작이 달라
/// 1분에 여러 번 돌 수 있다 — 훅은 여러 번 돌아도 결과가 같아야 한다.
///
/// 잠금은 트랜잭션에 건다. [`run_locked`] 처럼 세션에 걸면 훅이 패닉할 때 풀지 못한 채 커넥션이 풀로 돌아가,
/// 다른 인스턴스가 그 커넥션이 닫힐 때까지 훅을 부르지 못한다. 트랜잭션 잠금은 롤백되면 풀린다.
pub async fn run_site_minutely<S: crate::SiteHooks>(state: &AppState, site: &S) -> anyhow::Result<()> {
    run_site_minutely_within(state, site, SITE_MINUTELY_LIMIT).await
}

/// [`run_site_minutely`] 와 같되 시간 제한을 받는다. 멈춘 훅은 거기서 버려지고 잠금이 풀린다 (D-330).
/// 훅이 커밋하지 않은 트랜잭션은 롤백된다. 제한은 잠금을 얻고 돌려주는 데까지 모두 건다.
pub async fn run_site_minutely_within<S: crate::SiteHooks>(
    state: &AppState,
    site: &S,
    limit: std::time::Duration,
) -> anyhow::Result<()> {
    let run = async {
        let mut lock = state.pool.begin().await?;
        let got: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
            .bind(LOCK_SITE_MINUTELY)
            .fetch_one(&mut *lock)
            .await?;
        if !got {
            return Ok(()); // 다른 인스턴스가 실행 중 — 이번에는 건너뜀
        }
        let own = hook_state(state, limit);
        let result = site.minutely(&own).await;
        // 이 트랜잭션은 잠금만 쥔다 — 훅의 쓰기는 훅이 스스로 커밋한다.
        let _ = lock.rollback().await;
        own.pool.close().await;
        result
    };
    tokio::time::timeout(limit, run)
        .await
        .unwrap_or_else(|_| Err(anyhow::anyhow!("사이트의 분 단위 작업이 {}초 안에 끝나지 않아 멈췄다", limit.as_secs_f32())))
}

/// 훅에 줄 상태 — DB 커넥션만 따로 쓴다 (D-331).
///
/// 훅을 버려도 그 SQL 은 서버에서 계속 돌고, 커넥션은 답이 올 때까지 풀로 돌아오지 않는다. 앱의 풀을 주면 막힘이
/// 이어지는 동안 1분에 하나씩 빠져 사이트 전체가 멈춘다. 그래서 작은 풀을 새로 만들고, 거기서 보낸 SQL 은 훅의
/// 제한보다 먼저 **서버가** 끊게 한다. 훅이 SQL 을 보내지 않으면 커넥션도 만들지 않는다.
fn hook_state(state: &AppState, limit: std::time::Duration) -> AppState {
    let (statement, lock) = ((limit * 3 / 4).as_millis().max(1), (limit / 4).as_millis().max(1));
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(3)
        .acquire_timeout(limit)
        .after_connect(move |conn, _| {
            Box::pin(async move {
                sqlx::query(
                    "SELECT set_config('statement_timeout', $1, false), set_config('lock_timeout', $2, false),
                            set_config('idle_in_transaction_session_timeout', $1, false)",
                )
                .bind(statement.to_string())
                .bind(lock.to_string())
                .execute(conn)
                .await
                .map(|_| ())
            })
        })
        .connect_lazy_with(state.pool.connect_options().as_ref().clone());
    AppState { db: sea_orm::SqlxPostgresConnector::from_sqlx_postgres_pool(pool.clone()), pool, ..state.clone() }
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

    // 5. 로그성 테이블 보존기간 정리 (D-157)
    purge_logs(state).await?;

    // 6. 유령 기기 정리 (§12-2, D-172) — 재설치하면 새 device_id 가 생겨 옛 줄이 남는다.
    // 180일 미접속 기기는 자동으로 지운다. `api_tokens.device_id` 를 별도로 revoke 하지
    // 않는다 — refresh 토큰이 30일에 만료되므로 180일 미접속 기기가 아직 유효한 토큰을
    // 들고 있을 수 없다(만료가 이미 그 몫을 한다).
    let n = sqlx::query(
        "DELETE FROM user_devices WHERE last_seen_at < now() - interval '180 days'",
    )
    .execute(&state.pool)
    .await?
    .rows_affected();
    if n > 0 {
        tracing::info!("[maintenance] 유령 기기 {n}건 정리(180일 미접속)");
    }
    Ok(())
}

/// 보존기간이 지난 로그성 행을 지운다 (D-157).
///
/// 이 8개 테이블에는 **삭제 문이 한 건도 없었다** — 방문·API 호출·차단·검색마다 한 행씩
/// 영구히 쌓인다. 공격받을수록 빨리 커지는 것도 있고(`waf_events`), 응답 전문을 통째로
/// 들고 있는 것도 있다(`api_idempotency_keys.response_json`, 웹훅 payload).
/// 운영자가 아무것도 하지 않아도 디스크가 터지지 않는 것이 기본값이어야 한다.
///
/// 기간은 `site_settings`(관리자 조정 가능)에서 읽고, **0이면 그 테이블은 정리하지 않는다**
/// (보존이 필요한 규제 환경의 탈출구). 기본값 선정 기준:
/// - 방문·요청·검색·차단 로그(90일): 통계·사고 조사에 쓰는 창. 그 이상은 집계로 충분하다.
/// - 멱등키(7일): 재시도 창구의 수명. 이보다 오래된 키로 재시도하는 클라이언트는 없다.
/// - 발송 완료 메일·웹훅(30일): 배달 확인용. 실패 건은 **지우지 않는다**(원인 추적이 남아야 한다).
/// - `moderation_events`·`admin_audit_log`는 **정리 대상이 아니다** — ML 라벨(D-136)과
///   감사 증적(D-138)은 오래될수록 가치가 있고, 조용히 사라지면 안 된다.
async fn purge_logs(state: &AppState) -> anyhow::Result<()> {
    // (설정 키, 기본 일수, 테이블, 시각 컬럼, 추가 조건)
    let rules: [(&str, i64, &str, &str, &str); 6] = [
        // visitor_log 는 `created_at` 이 없다 — 일자 단위 집계 테이블이라 `visit_date`(DATE) 기준.
        ("retain_visitor_log_days", 90, "visitor_log", "visit_date", ""),
        ("retain_api_request_log_days", 90, "api_request_log", "created_at", ""),
        ("retain_waf_events_days", 90, "waf_events", "created_at", ""),
        ("retain_search_log_days", 90, "search_log", "created_at", ""),
        ("retain_idempotency_days", 7, "api_idempotency_keys", "created_at", ""),
        ("retain_sent_mail_days", 30, "mail_queue", "created_at", "AND status = 'sent'"),
    ];
    let mut purged = 0u64;
    for (key, default_days, table, ts_col, extra) in rules {
        let days = setting_i64(state, key, default_days).await;
        if days <= 0 {
            continue; // 0 = 보존(정리 안 함)
        }
        // 테이블·컬럼명은 코드 상수라 바인딩 대상이 아니다(값만 $1로 바인딩).
        let sql = format!(
            "DELETE FROM {table} WHERE {ts_col} < now() - ($1 || ' days')::interval {extra}"
        );
        match sqlx::query(&sql).bind(days.to_string()).execute(&state.pool).await {
            Ok(r) => purged += r.rows_affected(),
            // 한 테이블이 실패해도 나머지는 정리한다(예: 파생 사이트가 테이블을 안 쓸 수 있다).
            Err(e) => tracing::error!("[maintenance] {table} 보존정리 실패: {e}"),
        }
    }
    // 배달 이력은 성공 건만 — 실패 건은 원인 추적이 남아야 한다.
    let wh_days = setting_i64(state, "retain_webhook_delivery_days", 30).await;
    if wh_days > 0 {
        match sqlx::query(
            "DELETE FROM api_webhook_deliveries
             WHERE status = 'delivered' AND created_at < now() - ($1 || ' days')::interval",
        )
        .bind(wh_days.to_string())
        .execute(&state.pool)
        .await
        {
            Ok(r) => purged += r.rows_affected(),
            Err(e) => tracing::error!("[maintenance] api_webhook_deliveries 보존정리 실패: {e}"),
        }
    }
    if purged > 0 {
        tracing::info!("[maintenance] 로그 보존정리 {purged}행 삭제");
    }
    Ok(())
}
