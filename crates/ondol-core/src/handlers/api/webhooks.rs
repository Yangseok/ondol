use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tower_sessions::Session;

use crate::auth::{current_user, CurrentUser};
use crate::error::Result;
use crate::AppState;
use crate::handlers::{page_context, render};
use super::*;

const WEBHOOK_EVENTS: [&str; 3] = ["post.created", "comment.created", "order.created"];

/// HMAC-SHA256 (수신측 서명 검증용) — 외부 crate 없이 직접 구현.
fn hmac_sha256_hex(key: &[u8], msg: &[u8]) -> String {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let mut h = Sha256::new();
        h.update(key);
        k[..32].copy_from_slice(&h.finalize());
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut hi = Sha256::new();
    hi.update(ipad);
    hi.update(msg);
    let inner = hi.finalize();
    let mut ho = Sha256::new();
    ho.update(opad);
    ho.update(inner);
    ho.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

// ── 웹훅 SSRF 방어 (보안) ──
// 웹훅 URL은 개발자가 자유롭게 등록하므로, 사내망/루프백/링크로컬(클라우드 메타데이터
// 169.254.169.254 등)으로의 요청을 막는다. 등록 시 1차 검증 + 전송 시 재검증(DNS 리바인딩 대비).

/// URL에서 (host, port) 추출. http/https만 허용.
fn webhook_host_port(url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = authority.rsplit('@').next().unwrap_or(authority); // userinfo 제거
    if let Some(stripped) = hostport.strip_prefix('[') {
        // IPv6 리터럴 [::1]:port
        let (host, after) = stripped.split_once(']')?;
        let port = after.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default_port);
        return Some((host.to_string(), port));
    }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            (h.to_string(), p.parse().unwrap_or(default_port))
        }
        _ => (hostport.to_string(), default_port),
    };
    if host.is_empty() {
        return None;
    }
    Some((host, port))
}

/// 공인(라우팅 가능한) IP인가 — 사설/루프백/링크로컬/예약 대역을 전부 막는다.
fn is_global_ip(ip: &std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()        // 169.254/16 (메타데이터 포함)
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || o[0] == 0                  // 0.0.0.0/8
                || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64/10 CGNAT
                || o[0] >= 240)              // 240/4 예약(255 포함)
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() {
                return false;
            }
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_global_ip(&IpAddr::V4(v4));
            }
            let s = v6.segments();
            if (s[0] & 0xfe00) == 0xfc00 {
                return false; // unique-local fc00::/7
            }
            if (s[0] & 0xffc0) == 0xfe80 {
                return false; // link-local fe80::/10
            }
            true
        }
    }
}

/// 웹훅 대상 URL이 안전(공인 호스트)인지 — 호스트의 모든 해석 IP가 공인이어야 통과.
pub async fn webhook_url_is_safe(url: &str) -> bool {
    let Some((host, port)) = webhook_host_port(url) else {
        return false;
    };
    let addrs: Vec<std::net::IpAddr> = if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        vec![ip]
    } else {
        match tokio::net::lookup_host((host.as_str(), port)).await {
            Ok(it) => it.map(|sa| sa.ip()).collect(),
            Err(_) => return false,
        }
    };
    !addrs.is_empty() && addrs.iter().all(is_global_ip)
}

/// 이벤트 발생 → 구독 중인 활성 웹훅마다 전송 대기(delivery) 적재.
/// **의도된 best-effort**: 적재 실패가 본 요청(글 작성 등)을 막으면 안 되므로 오류는
/// 전파하지 않는다 — 단 은닉하지 않고 로그로 드러낸다 (D-100 후속).
pub async fn emit_event(state: &AppState, event_type: &str, payload: serde_json::Value) {
    let hooks: Vec<(i64, String)> = match sqlx::query_as("SELECT id, events FROM api_webhooks WHERE is_active")
        .fetch_all(&state.pool)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("[webhooks] 구독 조회 실패 — {event_type} 이벤트 유실: {e}");
            return;
        }
    };
    if hooks.is_empty() {
        return;
    }
    let body = json!({ "event": event_type, "data": payload }).to_string();
    for (id, events) in hooks {
        if events.split_whitespace().any(|e| e == event_type) {
            let event_id = uuid::Uuid::new_v4().simple().to_string();
            if let Err(e) = sqlx::query(
                "INSERT INTO api_webhook_deliveries(webhook_id, event_type, event_id, payload) VALUES($1,$2,$3,$4)",
            )
            .bind(id)
            .bind(event_type)
            .bind(&event_id)
            .bind(&body)
            .execute(&state.pool)
            .await
            {
                tracing::error!("[webhooks] 전송 적재 실패 (webhook {id}, {event_type}): {e}");
            }
        }
    }
}

/// 대기 중인 웹훅 전송을 처리(백그라운드 워커가 주기 호출). HMAC 서명 + 지수 백오프 재시도.
/// 대기 목록 조회 실패는 Err로 전파 — spawn_periodic이 로그를 남기고 다음 틱에 재시도한다.
/// 개별 전송의 상태 갱신 실패는 배치를 멈추지 않되 로그로 드러낸다 (D-100 후속).
pub async fn deliver_pending_webhooks(state: &AppState, client: &reqwest::Client) -> anyhow::Result<()> {
    let rows: Vec<(i64, String, String, String, i32, String, String)> = sqlx::query_as(
        r#"SELECT d.id, d.event_type, d.event_id, d.payload, d.attempts, w.url, w.secret
           FROM api_webhook_deliveries d JOIN api_webhooks w ON w.id = d.webhook_id
           WHERE d.status = 'pending' AND d.next_attempt_at <= now() AND w.is_active
           ORDER BY d.id LIMIT 20"#,
    )
    .fetch_all(&state.pool)
    .await?;

    for (id, etype, eid, payload, attempts, url, secret) in rows {
        // 전송 직전 재검증 (등록 후 DNS 리바인딩/레코드 변경 대비) — 안전하지 않으면 폐기
        if !webhook_url_is_safe(&url).await {
            if let Err(e) = sqlx::query(
                "UPDATE api_webhook_deliveries SET status='failed', last_code=-1 WHERE id=$1",
            )
            .bind(id)
            .execute(&state.pool)
            .await
            {
                tracing::error!("[webhooks] 상태 갱신 실패 (delivery {id}): {e}");
            }
            continue;
        }
        let sig = hmac_sha256_hex(secret.as_bytes(), payload.as_bytes());
        let resp = client
            .post(&url)
            .header("Content-Type", "application/json")
            .header("X-RBoard-Event", &etype)
            .header("X-RBoard-Delivery", &eid)
            .header("X-RBoard-Signature", format!("sha256={sig}"))
            .timeout(std::time::Duration::from_secs(10))
            .body(payload.clone())
            .send()
            .await;
        let code: Option<i32> = resp.as_ref().ok().map(|r| r.status().as_u16() as i32);
        let ok = code.map(|c| (200..300).contains(&c)).unwrap_or(false);
        let update = if ok {
            sqlx::query(
                "UPDATE api_webhook_deliveries SET status='delivered', attempts=attempts+1, last_code=$2 WHERE id=$1",
            )
            .bind(id)
            .bind(code)
        } else {
            let next = attempts + 1;
            if next >= 6 {
                sqlx::query(
                    "UPDATE api_webhook_deliveries SET status='failed', attempts=$2, last_code=$3 WHERE id=$1",
                )
                .bind(id)
                .bind(next)
                .bind(code)
            } else {
                let backoff = 60i32 * (1 << (next - 1)); // 60s,120s,240s,...
                sqlx::query(
                    "UPDATE api_webhook_deliveries
                     SET attempts=$2, last_code=$3, next_attempt_at = now() + make_interval(secs => $4)
                     WHERE id=$1",
                )
                .bind(id)
                .bind(next)
                .bind(code)
                .bind(backoff)
            }
        };
        if let Err(e) = update.execute(&state.pool).await {
            tracing::error!("[webhooks] 상태 갱신 실패 (delivery {id}): {e}");
        }
    }
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
struct WebhookRow {
    id: i64,
    url: String,
    events: String,
    is_active: bool,
    created_at: DateTime<Utc>,
}

async fn webhooks_render(
    state: &AppState,
    session: &Session,
    user: &Option<CurrentUser>,
    app_id: i64,
    error: Option<&str>,
    new_secret: Option<&str>,
) -> Result<Response> {
    let uid = user.as_ref().map(|u| u.id).unwrap_or(0);
    let app: Option<(String,)> =
        sqlx::query_as("SELECT name FROM api_clients WHERE id = $1 AND owner_user_id = $2")
            .bind(app_id)
            .bind(uid)
            .fetch_optional(&state.pool)
            .await?;
    let Some((app_name,)) = app else {
        return Ok(Redirect::to("/developer/apps").into_response());
    };
    let hooks = sqlx::query_as::<_, WebhookRow>(
        "SELECT id, url, events, is_active, created_at FROM api_webhooks WHERE client_id = $1 ORDER BY id DESC",
    )
    .bind(app_id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(state, session, user).await?;
    ctx.insert("app_id", &app_id);
    ctx.insert("app_name", &app_name);
    ctx.insert("hooks", &hooks);
    ctx.insert("events", &WEBHOOK_EVENTS);
    if let Some(e) = error {
        ctx.insert("error", e);
    }
    if let Some(s) = new_secret {
        ctx.insert("new_secret", s);
    }
    Ok(render(state, "developer/webhooks.html", &ctx)?.into_response())
}

/// GET /developer/apps/{id}/webhooks
pub async fn webhooks_page(State(state): State<AppState>, session: Session, Path(app_id): Path<i64>) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if user.is_none() {
        return Ok(Redirect::to("/login").into_response());
    }
    webhooks_render(&state, &session, &user, app_id, None, None).await
}

#[derive(Deserialize)]
pub struct WebhookForm {
    pub url: String,
    #[serde(default)]
    pub events: Vec<String>,
}

/// POST /developer/apps/{id}/webhooks — 웹훅 등록(시크릿 1회 노출)
pub async fn webhook_create(
    State(state): State<AppState>,
    session: Session,
    Path(app_id): Path<i64>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<WebhookForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user.clone() else {
        return Ok(Redirect::to("/login").into_response());
    };
    let owns: Option<(i64,)> = sqlx::query_as("SELECT id FROM api_clients WHERE id=$1 AND owner_user_id=$2")
        .bind(app_id)
        .bind(u.id)
        .fetch_optional(&state.pool)
        .await?;
    if owns.is_none() {
        return Ok(Redirect::to("/developer/apps").into_response());
    }
    let url = form.url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return webhooks_render(&state, &session, &user, app_id, Some("Enter an http(s) URL."), None).await;
    }
    // SSRF 방어: 사내망/루프백/메타데이터 주소로의 웹훅 등록 거부
    if !webhook_url_is_safe(url).await {
        return webhooks_render(&state, &session, &user, app_id,
            Some("Only public addresses are allowed (private/loopback/internal IPs are not)."), None).await;
    }
    let events: Vec<&str> = form.events.iter().map(String::as_str).filter(|e| WEBHOOK_EVENTS.contains(e)).collect();
    if events.is_empty() {
        return webhooks_render(&state, &session, &user, app_id, Some("Select at least one event."), None).await;
    }
    let secret = rand_token("whsec");
    // 저장 실패를 무시하면 존재하지 않는 웹훅의 시크릿을 성공 화면으로 보여주게 된다 → 전파(500)
    sqlx::query("INSERT INTO api_webhooks(client_id, url, secret, events) VALUES($1,$2,$3,$4)")
        .bind(app_id)
        .bind(url)
        .bind(&secret)
        .bind(events.join(" "))
        .execute(&state.pool)
        .await?;
    webhooks_render(&state, &session, &user, app_id, None, Some(&secret)).await
}

/// POST /developer/webhooks/{id}/delete
pub async fn webhook_delete(State(state): State<AppState>, session: Session, Path(id): Path<i64>) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user else {
        return Ok(Redirect::to("/login"));
    };
    let app: Option<(i64,)> = sqlx::query_as(
        "SELECT w.client_id FROM api_webhooks w JOIN api_clients c ON c.id=w.client_id WHERE w.id=$1 AND c.owner_user_id=$2",
    )
    .bind(id)
    .bind(u.id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((client_id,)) = app else {
        return Ok(Redirect::to("/developer/apps"));
    };
    // 삭제 실패를 무시하면 사용자는 지워졌다고 믿는데 웹훅이 계속 발사된다 → 전파(500)
    sqlx::query("DELETE FROM api_webhooks WHERE id=$1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to(&format!("/developer/apps/{client_id}/webhooks")))
}

#[cfg(test)]
mod tests {
    use super::super::oauth::pkce_s256;
    use super::{hmac_sha256_hex, is_global_ip, webhook_host_port};

    #[test]
    fn webhook_host_port_parses() {
        assert_eq!(webhook_host_port("https://a.com/x"), Some(("a.com".into(), 443)));
        assert_eq!(webhook_host_port("http://a.com:8080/x?y"), Some(("a.com".into(), 8080)));
        assert_eq!(webhook_host_port("http://u:p@a.com/x"), Some(("a.com".into(), 80)));
        assert_eq!(webhook_host_port("http://[::1]:9000/"), Some(("::1".into(), 9000)));
        assert_eq!(webhook_host_port("ftp://a.com"), None); // http(s)만
        assert_eq!(webhook_host_port("notaurl"), None);
    }

    #[test]
    fn ssrf_blocks_internal_addresses() {
        let blocked = [
            "127.0.0.1", "10.0.0.1", "172.16.5.5", "192.168.1.1",
            "169.254.169.254", // 클라우드 메타데이터
            "0.0.0.0", "100.64.0.1", "::1", "fe80::1", "fc00::1",
            "::ffff:127.0.0.1", // IPv4-mapped 루프백
        ];
        for ip in blocked {
            assert!(!is_global_ip(&ip.parse().unwrap()), "{ip} 는 내부망 — 차단되어야 함");
        }
        let allowed = ["8.8.8.8", "1.1.1.1", "203.0.113.9", "2606:4700:4700::1111"];
        for ip in allowed {
            // 203.0.113.x는 documentation 대역이라 차단됨 — 공인 예시만 통과 확인
            if ip == "203.0.113.9" {
                assert!(!is_global_ip(&ip.parse().unwrap()));
                continue;
            }
            assert!(is_global_ip(&ip.parse().unwrap()), "{ip} 는 공인 — 허용되어야 함");
        }
    }

    #[test]
    fn hmac_sha256_rfc4231_case2() {
        // RFC 4231 Test Case 2
        assert_eq!(
            hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn pkce_s256_known() {
        // RFC 7636 부록 B 예시
        assert_eq!(
            pkce_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
}
