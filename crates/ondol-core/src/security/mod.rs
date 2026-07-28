//! CSRF 방어 (D-016): 세션에 저장된 토큰과 폼의 csrf_token 값을 비교하는 미들웨어.
//! - 일반 폼(urlencoded): 본문을 버퍼링해 csrf_token 필드 검사 후 본문 복원
//! - 멀티파트 폼(파일 업로드): 본문이 크므로 쿼리 스트링의 csrf_token 검사
//!
//! 토큰 발급은 handlers::page_context()에서 수행한다.


mod captcha;
mod csrf;
mod headers;
mod ip;
mod rules;
mod throttle;
mod waf;

pub use captcha::*;
pub use csrf::*;
pub use headers::*;
pub use ip::*;
pub use rules::*;
pub use throttle::*;
pub use waf::*;

use axum::body::{to_bytes, Body};
use axum::extract::Request;
use axum::extract::{ConnectInfo, State};
use axum::http::{header::CONTENT_TYPE, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use crate::AppState;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tower_sessions::Session;

#[cfg(test)]
mod tests {
    use super::{client_ip, LoginThrottle};
    use crate::config::Config;
    use std::net::IpAddr;

    #[test]
    fn login_throttle_locks_after_threshold_and_resets() {
        let t = LoginThrottle::new();
        let key = "1.2.3.4|alice";
        assert!(!t.is_locked(key));
        for _ in 0..4 {
            t.note_failure(key);
        }
        assert!(!t.is_locked(key), "4회까지는 허용");
        t.note_failure(key); // 5회째 = 임계
        assert!(t.is_locked(key), "5회 도달 시 잠금");
        // 성공 시 해제
        t.reset(key);
        assert!(!t.is_locked(key));
        // 다른 키는 독립적
        for _ in 0..5 {
            t.note_failure("1.2.3.4|bob");
        }
        assert!(t.is_locked("1.2.3.4|bob"));
        assert!(!t.is_locked("9.9.9.9|bob"), "IP가 다르면 별개");
    }

    fn cfg_with_proxies(list: &str) -> Config {
        let trusted_proxies = list
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter_map(|s| {
                s.parse::<ipnet::IpNet>()
                    .ok()
                    .or_else(|| s.parse::<IpAddr>().ok().map(ipnet::IpNet::from))
            })
            .collect();
        Config {
            pay_mock: false,
            database_url: String::new(),
            bind_addr: String::new(),
            max_upload_mb: 20,
            upload_dir: String::new(),
            storage_backend: "local".into(),
            s3_bucket: String::new(),
            s3_region: String::new(),
            s3_endpoint: String::new(),
            s3_access_key_id: String::new(),
            s3_secret_access_key: String::new(),
            s3_prefix: String::new(),
            upload_public_base_url: String::new(),
            site_url: String::new(),
            trusted_proxies,
            db_max_connections: 10,
            session_secure: false,
            security_csp: None,
            metrics_enabled: false,
            template_dir: String::new(),
            site_template_dir: None,
            site_i18n_dir: None,
            site_timezone: "Asia/Seoul".into(),
            static_dir: String::new(),
            themes_dir: String::new(),
            skins_dir: String::new(),
            app_secret: String::new(),
            oauth: vec![],
            default_lang: "ko".to_string(),
            ai_daily_limit: 50,
            ai_timeout_secs: 300,
            typst_bin: "typst".to_string(),
            slow_request_ms: 500,
            turnstile_site_key: String::new(),
            turnstile_secret_key: String::new(),
            redis_url: String::new(),
            reserve_hold_ttl_secs: 120,
            reserve_admit_per_sec: 50,
            reserve_admission_ttl_secs: 600,
            reserve_max_holds_per_user: 4,
            ml_model_dir: "models".to_string(),
        }
    }

    fn xff(value: &str) -> axum::http::HeaderMap {
        let mut h = axum::http::HeaderMap::new();
        h.insert("x-forwarded-for", value.parse().unwrap());
        h
    }

    #[test]
    fn no_trusted_proxies_ignores_xff() {
        // 프록시 미설정 시 소켓 IP를 그대로 쓰고 XFF는 완전히 무시한다 (위조 불가)
        let c = cfg_with_proxies("");
        let peer: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!(client_ip(&c, peer, &xff("1.2.3.4")), peer);
    }

    #[test]
    fn untrusted_peer_cannot_spoof_via_xff() {
        // 신뢰 목록에 없는 직접 접속 클라이언트가 XFF로 IP를 위조해도 무시된다
        let c = cfg_with_proxies("10.0.0.0/24");
        let peer: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!(client_ip(&c, peer, &xff("1.2.3.4")), peer);
    }

    #[test]
    fn trusted_proxy_restores_real_client_from_xff() {
        // 신뢰 프록시를 경유하면 XFF 오른쪽부터 신뢰 IP를 걷어내고 실제 클라이언트를 채택
        let c = cfg_with_proxies("10.0.0.1");
        let peer: IpAddr = "10.0.0.1".parse().unwrap();
        let client: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!(client_ip(&c, peer, &xff("203.0.113.9, 10.0.0.1")), client);
    }

    #[test]
    fn rate_limiter_counts_per_ip_within_window() {
        let rl = super::RateLimiter::new();
        assert_eq!(rl.hit("1.1.1.1"), 1);
        assert_eq!(rl.hit("1.1.1.1"), 2);
        assert_eq!(rl.hit("1.1.1.1"), 3);
        // 다른 IP는 독립 카운트
        assert_eq!(rl.hit("2.2.2.2"), 1);
    }
}
