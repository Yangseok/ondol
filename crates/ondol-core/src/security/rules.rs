//! 보안 규칙(WAF·IP 목록) 인프로세스 캐시 (D-085) — 관리자 저장 시 무효화 + TTL 60초.

use super::*;
use crate::domain::waf;

/// 미들웨어가 요청마다 참조하는 보안 규칙 스냅샷(WAF 3키 + IP 차단/허용 2키).
pub struct SecurityRules {
    pub waf: waf::Rules,
    pub banned_ips: String,
    pub admin_ips: String,
}

/// 보안 규칙 인프로세스 캐시 — waf_guard/ip_guard가 **요청마다 DB를 치지 않게** 한다
/// (D-074 실측 후속: 최외곽 두 미들웨어가 전 요청에서 site_settings를 2회 조회하던 것 제거).
/// 갱신: ①관리자 저장(설정/WAF) 시 `invalidate()` 즉시 반영 ②TTL 60초 — 다중 인스턴스(D-025)나
/// 직접 SQL 변경도 1분 내 수렴. 조회 실패 시 이전 스냅샷 유지(없으면 빈 규칙 fail-open).
pub struct RuleCache {
    slot: arc_swap::ArcSwapOption<(Instant, SecurityRules)>,
}

impl Default for RuleCache {
    fn default() -> Self {
        Self::new()
    }
}

impl RuleCache {
    pub fn new() -> Self {
        Self { slot: arc_swap::ArcSwapOption::const_empty() }
    }

    /// 다음 get()이 DB에서 다시 읽게 한다 — 규칙을 저장하는 관리자 핸들러가 호출.
    pub fn invalidate(&self) {
        self.slot.store(None);
    }

    pub async fn get(&self, pool: &sqlx::PgPool) -> std::sync::Arc<(Instant, SecurityRules)> {
        let stale = self.slot.load_full();
        if let Some(cur) = &stale {
            if cur.0.elapsed() < Duration::from_secs(60) {
                return cur.clone();
            }
        }
        let rows: Result<Vec<(String, String)>, _> = sqlx::query_as(
            "SELECT key, value FROM site_settings
             WHERE key IN ('waf_ua_block','waf_honeypots','waf_rate_limit','banned_ips','admin_ips',
                           'geo_bot_enforce','geo_bot_blocked')",
        )
        .fetch_all(pool)
        .await;
        let rows = match rows {
            Ok(r) => r,
            // 조회 실패: 이전 스냅샷이 있으면 그대로(재시도는 다음 요청), 없으면 빈 규칙(fail-open)
            Err(_) => match stale {
                Some(cur) => return cur,
                None => Vec::new(),
            },
        };
        let get = |k: &str| {
            rows.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("")
        };
        let mut waf = waf::Rules::parse(get("waf_ua_block"), get("waf_honeypots"), get("waf_rate_limit"));
        // GEO 강제 차단 (D-110): robots.txt를 무시하는 AI 봇을 WAF UA 규칙으로도 막는다.
        // 강제가 켜져 있을 때만 차단 정책의 봇 UA를 WAF ua_block에 합류시킨다(캐시 경로 재사용).
        if get("geo_bot_enforce") == "1" {
            let policy = crate::domain::geo::BotPolicy::from_json(get("geo_bot_blocked"));
            waf.ua_block.extend(crate::domain::geo::enforced_ua_blocks(&policy));
        }
        let fresh = std::sync::Arc::new((
            Instant::now(),
            SecurityRules {
                waf,
                banned_ips: get("banned_ips").to_string(),
                admin_ips: get("admin_ips").to_string(),
            },
        ));
        self.slot.store(Some(fresh.clone()));
        fresh
    }
}
