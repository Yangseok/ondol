//! 인스턴스 간 설정 전파 (D-174) — **한 대에서 바꾼 설정을 나머지가 따라오게** 한다.
//!
//! 문제는 이랬다: 관리자가 테마를 바꾸면 `reload_tera`(D-066 P2)가 **그 요청을 받은 인스턴스의**
//! Tera 만 교체한다. 나머지 인스턴스는 재시작 전까지 옛 테마로 응답한다 — 같은 사이트인데
//! 새로고침할 때마다 화면이 달라진다. 보안 규칙 캐시(D-085)는 TTL 60초라 알아서 수렴하지만,
//! 테마·스킨 캐시는 **수렴하는 장치가 없어** 영영 어긋난 채 남는다.
//!
//! ## 왜 채팅 버스([`crate::realtime`])를 쓰지 않는가
//!
//! 그 버스는 feature `chat` 을 켠 배포에만 있고 `ChatEvent` 타입에 묶여 있다. 설정 전파는
//! **코어 관심사**라 채팅을 쓰지 않는 파생 사이트에서도 돌아야 한다. 전송 방식(PG LISTEN/NOTIFY)만
//! 같은 발상을 빌리고 구현은 따로 둔다 — 대신 여기엔 Redis 분기가 없다(설정 변경은 하루 몇 번이라
//! PG 로 차고 넘친다).
//!
//! ## NOTIFY 하나로는 부족하다 — 버전 + 폴링 백스톱
//!
//! `pg_notify` 는 전달을 보장하지 않는다. 채팅은 유실돼도 사용자가 재조회하면 메워지지만,
//! **설정은 다시 조회하는 사람이 없다** — 알림 한 번을 놓친 인스턴스는 영영 낡은 테마로 남는다.
//! 그래서 두 겹으로 간다:
//!
//! 1. `site_settings.config_version` 정수 카운터를 올리고 그 번호를 NOTIFY 한다(즉시 전파).
//! 2. 30초마다 DB 의 번호를 확인한다(백스톱). 알림을 놓쳐도 여기서 따라잡는다.
//!
//! 판단이 **번호 비교**라 중복 수신·재전송이 전부 멱등이다. 발행자 자신도 같은 알림을 받지만
//! 이미 그 번호까지 적용했으므로 그냥 지나간다 — `realtime` 의 `origin` 봉투 같은 장치가 필요 없다.

use std::sync::atomic::{AtomicI64, Ordering};

/// LISTEN/NOTIFY 채널 — 페이로드는 버전 번호 문자열 하나다(8000바이트 상한과 무관하게 작다).
pub const CONFIG_CHANNEL: &str = "ondol_config";

/// `site_settings` 의 카운터 키.
pub const CONFIG_VERSION_KEY: &str = "config_version";

/// 알림을 놓쳤을 때 따라잡는 주기. 설정 변경은 드물어 이 조회(정수 1건)는 무시할 수준이다.
const BACKSTOP_SECS: u64 = 30;

/// 이 프로세스가 적용을 마친 설정 버전. 프로세스 전역이 정확한 범위다 —
/// 캐시(Tera·스킨 기능)가 프로세스 전역이기 때문이다.
static APPLIED_VERSION: AtomicI64 = AtomicI64::new(0);

/// 설정 버전을 올리고 다른 인스턴스에 알린다 — **설정을 바꾼 쪽이 부른다**.
///
/// 호출부가 잊을 수 있는 자리에 두지 않고 [`crate::reload_tera`] 안에 넣었다(D-144 의 교훈:
/// 무효화 지점이 흩어지면 언젠가 하나가 빠진다). 실패는 **삼키지 않고 로그로 드러내되**
/// 요청을 실패시키지는 않는다 — 로컬 적용은 이미 끝났고, 다른 인스턴스는 백스톱이 따라잡는다.
pub async fn bump_config_version(pool: &sqlx::PgPool) {
    let bumped: Result<(String,), _> = sqlx::query_as(
        "INSERT INTO site_settings (key, value) VALUES ($1, '1')
         ON CONFLICT (key) DO UPDATE
           SET value = (COALESCE(NULLIF(site_settings.value, '')::BIGINT, 0) + 1)::TEXT
         RETURNING value",
    )
    .bind(CONFIG_VERSION_KEY)
    .fetch_one(pool)
    .await;

    let version = match bumped {
        Ok((v,)) => v.parse::<i64>().unwrap_or(0),
        Err(e) => {
            tracing::warn!(
                target: "ondol_core::worker",
                "[cluster] 설정 버전 증가 실패: {e} — 다른 인스턴스는 백스톱으로 따라잡는다"
            );
            return;
        }
    };
    // 내가 올린 번호는 이미 적용한 상태다. 먼저 기록해야 곧 되돌아올 내 알림에 다시 리로드하지 않는다.
    APPLIED_VERSION.fetch_max(version, Ordering::SeqCst);

    if let Err(e) = sqlx::query("SELECT pg_notify($1, $2)")
        .bind(CONFIG_CHANNEL)
        .bind(version.to_string())
        .execute(pool)
        .await
    {
        tracing::warn!(
            target: "ondol_core::worker",
            "[cluster] pg_notify 실패: {e} — 다른 인스턴스는 백스톱({BACKSTOP_SECS}초)으로 따라잡는다"
        );
    }
}

/// DB 의 현재 설정 버전. 없으면 0(아직 아무도 바꾸지 않았다).
async fn current_version(pool: &sqlx::PgPool) -> anyhow::Result<i64> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT value FROM site_settings WHERE key = $1")
            .bind(CONFIG_VERSION_KEY)
            .fetch_optional(pool)
            .await?;
    Ok(row.and_then(|(v,)| v.parse::<i64>().ok()).unwrap_or(0))
}

/// 이 버전이 새 것이면 표시하고 `true` 를 돌려준다 (순수한 판단 — 테스트 대상).
///
/// `fetch_max` 라 동시에 두 알림이 와도 낮은 쪽이 높은 쪽을 되돌리지 못한다.
fn mark_if_newer(version: i64) -> bool {
    APPLIED_VERSION.fetch_max(version, Ordering::SeqCst) < version
}

/// 기동 시 현재 버전을 "적용된 것"으로 표시한다 — 방금 읽은 설정이 곧 최신이므로
/// 기동 직후 불필요한 리로드를 하지 않는다.
pub async fn init(pool: &sqlx::PgPool) {
    if let Ok(v) = current_version(pool).await {
        APPLIED_VERSION.fetch_max(v, Ordering::SeqCst);
    }
}

/// 설정 전파 수신을 시작한다 — `run()` 이 소유하는 인프라 태스크 (D-100).
///
/// 리스너와 백스톱 **둘 다** 띄운다. 리스너만 두면 알림 유실이 영구 발산으로 남고,
/// 백스톱만 두면 반영까지 최대 30초가 걸린다.
pub fn start(state: crate::AppState) {
    let listener_state = state.clone();
    tokio::spawn(async move {
        loop {
            match listen_loop(&listener_state).await {
                Ok(()) => tracing::warn!(
                    target: "ondol_core::worker",
                    "[cluster] LISTEN 연결 종료 — 재연결"
                ),
                Err(e) => tracing::error!(
                    target: "ondol_core::worker",
                    "[cluster] LISTEN 실패: {e} — 5초 후 재연결"
                ),
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });

    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(BACKSTOP_SECS)).await;
            match current_version(&state.pool).await {
                Ok(v) if mark_if_newer(v) => {
                    tracing::info!(
                        target: "ondol_core::worker",
                        "[cluster] 백스톱이 설정 변경 감지(v{v}) — 알림을 놓쳤다"
                    );
                    apply(&state).await;
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(
                    target: "ondol_core::worker",
                    "[cluster] 설정 버전 조회 실패: {e}"
                ),
            }
        }
    });
}

async fn listen_loop(state: &crate::AppState) -> anyhow::Result<()> {
    let mut listener = sqlx::postgres::PgListener::connect_with(&state.pool).await?;
    listener.listen(CONFIG_CHANNEL).await?;
    tracing::info!(target: "ondol_core::worker", "[cluster] LISTEN {CONFIG_CHANNEL} 시작");
    loop {
        let notification = listener.recv().await?;
        let Ok(version) = notification.payload().parse::<i64>() else {
            tracing::warn!(target: "ondol_core::worker", "[cluster] 해석할 수 없는 payload — 건너뜀");
            continue;
        };
        // 내가 올린 번호면 이미 적용돼 있어 여기서 걸러진다.
        if mark_if_newer(version) {
            tracing::info!(target: "ondol_core::worker", "[cluster] 설정 변경 수신(v{version}) — 반영");
            apply(&state.clone()).await;
        }
    }
}

/// 다른 인스턴스가 바꾼 설정을 이 프로세스에 반영한다.
///
/// 실패해도 **살아 있는 Tera 는 그대로**다(ArcSwap) — 낡은 화면이 나갈지언정 응답은 계속한다.
/// 그래서 여기서는 로그만 남기고 다음 신호를 기다린다.
async fn apply(state: &crate::AppState) {
    // reload_tera 가 스킨 기능 캐시 무효화까지 함께 한다(D-144).
    // **로컬 전용** 버전을 부른다 — 여기서 다시 bump 하면 인스턴스끼리 알림을 주고받는 무한 루프가 된다.
    if let Err(e) = crate::reload_tera_local(state).await {
        tracing::error!(target: "ondol_core::worker", "[cluster] 테마 재적재 실패: {e}");
    }
    // 보안 규칙은 TTL 60초로도 수렴하지만, 차단 IP 추가가 60초 늦게 먹는 것과
    // 즉시 먹는 것은 사고 대응에서 다른 이야기다.
    state.rules_cache.invalidate();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 버전 비교가 이 설계의 전부다 — 중복·역순 알림이 와도 한 번만, 되돌아가지 않게.
    #[test]
    fn newer_versions_apply_once_and_never_regress() {
        APPLIED_VERSION.store(0, Ordering::SeqCst);

        assert!(mark_if_newer(3), "처음 보는 번호는 적용한다");
        assert!(!mark_if_newer(3), "같은 번호가 또 와도 두 번 적용하지 않는다");
        assert!(!mark_if_newer(1), "늦게 도착한 옛 번호가 최신을 되돌리면 안 된다");
        assert_eq!(APPLIED_VERSION.load(Ordering::SeqCst), 3);

        assert!(mark_if_newer(4), "다음 번호는 다시 적용한다");
    }
}
