//! Apple 로그인의 암호 계층 (§11-1) — `id_token` 서명 검증과 `client_secret` 서명.
//!
//! ## 왜 순수 함수인가
//!
//! 두 함수 모두 **네트워크를 타지 않는다**. JWKS 를 가져오는 것은 호출부의 일이고, 여기서는
//! 이미 받은 JWKS 를 인자로 받는다. 그래야 Apple 자격증명 없이도 테스트가 붙는다 —
//! 테스트가 자기 키로 토큰을 서명하고, 그 키로 만든 JWKS 를 넘겨 검증기를 실제로 돌린다.
//!
//! 이 경계를 두지 않으면 "실 키가 생길 때까지 확인 불가"인 코드가 되고, 그런 코드는
//! 실 키가 생기는 날 처음 실행된다.
//!
//! ## 서명 검증을 직접 쓰지 않는다
//!
//! RSA·ECDSA 서명 검증을 손으로 쓰면 취약점을 손으로 쓰는 것이다. `jsonwebtoken` 이 한다.
//! 여기서 하는 일은 **그것을 올바르게 부르는 것**이다 — 알고리즘을 우리가 정하고(토큰이 정하게
//! 두면 `alg: none` 우회가 열린다), 키를 `kid` 로 고르고, 클레임 판정을 도메인에 넘긴다.

use crate::domain::apple_auth::{
    self, AppleClaims, ClaimError, ClientSecretClaims, APPLE_ISSUER,
};

/// 검증 실패 이유 — 호출부가 로그를 구분할 수 있게 나눈다.
#[derive(Debug)]
pub enum VerifyError {
    /// 토큰 형태가 어긋나 `kid` 조차 못 읽었다
    Malformed,
    /// JWKS 에 그 `kid` 가 없다 (키 회전 중이거나 우리 토큰이 아니다)
    UnknownKey,
    /// 서명이 맞지 않는다
    BadSignature,
    /// 서명은 맞지만 클레임을 받아들일 수 없다
    Claims(ClaimError),
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed => write!(f, "malformed token"),
            Self::UnknownKey => write!(f, "unknown kid"),
            Self::BadSignature => write!(f, "bad signature"),
            Self::Claims(e) => write!(f, "claims rejected: {e:?}"),
        }
    }
}

/// `id_token` 을 검증하고 클레임을 돌려준다 (순수 — JWKS 는 인자로 받는다).
///
/// 순서가 규칙이다: **`kid` 로 키를 고르고 → 그 키로만 서명을 검증하고 → 클레임을 판정한다.**
/// 모든 키로 차례로 시도하면 Apple 이 키를 회전하는 동안 옛 키 토큰이 계속 통과한다.
pub fn verify_id_token(
    token: &str,
    jwks: &serde_json::Value,
    audiences: &[String],
    expected_nonce: Option<&str>,
    now_unix: i64,
) -> Result<AppleClaims, VerifyError> {
    use jsonwebtoken::{Algorithm, DecodingKey, Validation};

    let kid = apple_auth::peek_kid(token).ok_or(VerifyError::Malformed)?;
    let keys = apple_auth::parse_jwks(jwks);
    let key = apple_auth::select_key(&keys, Some(&kid)).ok_or(VerifyError::UnknownKey)?;

    let decoding = DecodingKey::from_rsa_components(&key.n, &key.e)
        .map_err(|_| VerifyError::UnknownKey)?;

    // **알고리즘을 우리가 정한다.** 토큰의 `alg` 를 믿으면 서명 없는 토큰이 통과할 수 있다.
    let mut v = Validation::new(Algorithm::RS256);
    // 만료·발급자·대상은 **도메인이 판정한다**(`accept_claims`) — 판정 규칙이 두 곳에 있으면
    // 언젠가 갈린다. 라이브러리에는 서명 검증만 맡긴다.
    v.validate_exp = false;
    v.validate_aud = false;
    v.set_issuer(&[APPLE_ISSUER]);

    let data = jsonwebtoken::decode::<AppleClaims>(token, &decoding, &v)
        .map_err(|_| VerifyError::BadSignature)?;

    apple_auth::accept_claims(&data.claims, audiences, expected_nonce, now_unix)
        .map_err(VerifyError::Claims)?;
    Ok(data.claims)
}

/// `client_secret` JWT 를 만든다 (순수 — 개인키를 인자로 받는다).
///
/// Apple 의 `client_secret` 은 정적 문자열이 아니라 **개인키(.p8)로 서명한 ES256 JWT** 다.
/// 매 요청 새로 만든다 — 캐시해 두고 재사용할 이유가 없고(서명은 싸다), 캐시하면 만료 관리를
/// 우리가 떠안는다.
pub fn client_secret_jwt(
    team_id: &str,
    key_id: &str,
    client_id: &str,
    private_key_pem: &str,
    now_unix: i64,
) -> anyhow::Result<String> {
    use jsonwebtoken::{Algorithm, EncodingKey, Header};

    let claims: ClientSecretClaims = apple_auth::client_secret_claims(team_id, client_id, now_unix);
    let mut header = Header::new(Algorithm::ES256);
    // Apple 은 헤더의 `kid` 로 어느 키로 서명했는지 안다 — 없으면 검증조차 시도하지 못한다.
    header.kid = Some(key_id.to_string());
    let key = EncodingKey::from_ec_pem(private_key_pem.as_bytes())
        .map_err(|e| anyhow::anyhow!("Apple 개인키(.p8) 파싱 실패 — PEM 형식과 줄바꿈을 확인하세요: {e}"))?;
    Ok(jsonwebtoken::encode(&header, &claims, &key)?)
}

// ───────────────────────── JWKS 가져오기 (네트워크 — 순수 아님) ─────────────────────────

/// Apple 공개키 캐시 — `(JWKS, 가져온 시각)`.
///
/// **인스턴스마다 따로 갖는다.** 이것은 공개키 캐시이므로 인스턴스가 각자 들고 있어도 답이
/// 달라지지 않는다 — 로그인 잠금 카운터와 성격이 다르다(D-179 의 구분). 미스는 그냥 한 번 더
/// 가져오는 것이고, 그 비용은 로그인 경로에서 무시할 수준이다.
static JWKS_CACHE: std::sync::Mutex<Option<(serde_json::Value, i64)>> =
    std::sync::Mutex::new(None);

/// 캐시 수명. Apple 은 키를 자주 바꾸지 않지만, 회전했을 때 하루를 기다리게 하지는 않는다.
const JWKS_TTL_SECS: i64 = 3_600;

/// Apple JWKS 를 가져온다(캐시 경유).
///
/// **가져오기 실패 시 낡은 캐시를 쓴다.** Apple 이 잠깐 안 될 때 전 사용자의 로그인을 막는 것보다,
/// 조금 오래된 공개키로 검증을 계속하는 편이 안전하다 — 공개키는 비밀이 아니고, 서명이 맞지
/// 않으면 어차피 거부된다. 캐시도 없으면 그때는 거부한다(fail-closed).
pub async fn fetch_jwks(http: &reqwest::Client, now_unix: i64) -> Option<serde_json::Value> {
    if let Some((cached, at)) = JWKS_CACHE.lock().ok().and_then(|g| g.clone()) {
        if now_unix.saturating_sub(at) < JWKS_TTL_SECS {
            return Some(cached);
        }
    }
    let fetched = http
        .get(apple_auth::APPLE_JWKS_URL)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .ok()
        .filter(|r| r.status().is_success());
    let parsed = match fetched {
        Some(r) => r.text().await.ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()),
        None => None,
    };
    match parsed {
        Some(v) if !apple_auth::parse_jwks(&v).is_empty() => {
            if let Ok(mut g) = JWKS_CACHE.lock() {
                *g = Some((v.clone(), now_unix));
            }
            Some(v)
        }
        // 응답이 왔지만 쓸 키가 없으면 캐시를 덮지 않는다 — 빈 목록으로 덮으면 그 순간부터
        // 모든 로그인이 막힌다(그리고 원인은 우리 캐시에 있다).
        _ => {
            tracing::warn!("[apple] JWKS 갱신 실패 — 캐시된 키로 계속한다");
            JWKS_CACHE.lock().ok().and_then(|g| g.clone()).map(|(v, _)| v)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jsonwebtoken::{Algorithm, EncodingKey, Header};
    use serde_json::json;

    /// 테스트 전용 RSA 키쌍 — Apple 자격증명 없이 검증기를 **실제로** 돌리기 위한 것이다.
    /// (`openssl genrsa 2048` 로 한 번 만들어 고정. 공개 저장소에 있으므로 어디에도 쓰이지 않는다.)
    const TEST_RSA_PRIVATE: &str = include_str!("../../tests/fixtures/test_rsa_private.pem");
    /// 위 키의 modulus/exponent (base64url) — JWKS 를 흉내 내는 데 쓴다.
    const TEST_RSA_N: &str = include_str!("../../tests/fixtures/test_rsa_n.txt");

    fn jwks() -> serde_json::Value {
        json!({ "keys": [
            { "kty": "RSA", "kid": "testkey", "n": TEST_RSA_N.trim(), "e": "AQAB" }
        ]})
    }

    fn sign(claims: serde_json::Value, kid: &str) -> String {
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(kid.to_string());
        let key = EncodingKey::from_rsa_pem(TEST_RSA_PRIVATE.as_bytes()).expect("테스트 키 파싱");
        jsonwebtoken::encode(&header, &claims, &key).expect("서명")
    }

    fn claims(over: serde_json::Value) -> serde_json::Value {
        let mut base = json!({
            "iss": APPLE_ISSUER,
            "aud": "com.example.app",
            "sub": "001234.abcdef",
            "exp": 9_999_999_999i64,
        });
        for (k, v) in over.as_object().cloned().unwrap_or_default() {
            base[k] = v;
        }
        base
    }

    fn auds() -> Vec<String> {
        vec!["com.example.app".to_string()]
    }

    #[test]
    fn a_correctly_signed_token_verifies_and_yields_the_subject() {
        let token = sign(claims(json!({})), "testkey");
        let c = verify_id_token(&token, &jwks(), &auds(), None, 1_000).expect("검증 성공");
        // `sub` 가 `user_identities.provider_uid` 로 저장되는 값이다.
        assert_eq!(c.sub, "001234.abcdef");
    }

    #[test]
    fn a_token_signed_by_another_key_is_rejected() {
        // 같은 kid 를 주장하지만 **다른 키**로 서명한 토큰. 서명 검증이 유일한 방어선이다.
        let other = include_str!("../../tests/fixtures/test_rsa_private2.pem");
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some("testkey".to_string());
        let key = EncodingKey::from_rsa_pem(other.as_bytes()).expect("두 번째 테스트 키");
        let token = jsonwebtoken::encode(&header, &claims(json!({})), &key).unwrap();

        let err = verify_id_token(&token, &jwks(), &auds(), None, 1_000).unwrap_err();
        assert!(matches!(err, VerifyError::BadSignature), "실제 결과: {err}");
    }

    #[test]
    fn an_unsigned_token_does_not_slip_through() {
        // `alg: none` — 알고리즘을 토큰이 정하게 두면 열리는 고전적 우회다.
        // 우리가 RS256 을 지정하므로 서명 검증 단계에서 막힌다.
        let header = base64_url(br#"{"alg":"none","kid":"testkey"}"#);
        let payload = base64_url(claims(json!({})).to_string().as_bytes());
        let token = format!("{header}.{payload}.");
        let err = verify_id_token(&token, &jwks(), &auds(), None, 1_000).unwrap_err();
        assert!(matches!(err, VerifyError::BadSignature), "실제 결과: {err}");
    }

    #[test]
    fn a_token_naming_a_key_we_do_not_have_is_rejected_not_guessed() {
        let token = sign(claims(json!({})), "회전된옛키");
        let err = verify_id_token(&token, &jwks(), &auds(), None, 1_000).unwrap_err();
        // 다른 키로 시도해 보지 않는다 — 시도하면 키 회전의 뜻이 없어진다.
        assert!(matches!(err, VerifyError::UnknownKey), "실제 결과: {err}");
    }

    #[test]
    fn claim_rules_still_apply_to_a_perfectly_signed_token() {
        // 서명이 맞다고 우리 토큰인 것은 아니다 — Apple 이 다른 앱에 발급한 토큰도 서명은 맞다.
        let token = sign(claims(json!({ "aud": "com.attacker.app" })), "testkey");
        let err = verify_id_token(&token, &jwks(), &auds(), None, 1_000).unwrap_err();
        assert!(matches!(err, VerifyError::Claims(ClaimError::Audience)), "실제 결과: {err}");
    }

    #[test]
    fn an_expired_token_is_rejected_by_our_own_clock() {
        // 만료 판정을 도메인이 하므로 시각을 주입해 확인할 수 있다(라이브러리에 맡기면 못 한다).
        let token = sign(claims(json!({ "exp": 1_000 })), "testkey");
        let err = verify_id_token(&token, &jwks(), &auds(), None, 100_000).unwrap_err();
        assert!(matches!(err, VerifyError::Claims(ClaimError::Expired)), "실제 결과: {err}");
    }

    #[test]
    fn a_requested_nonce_is_enforced_end_to_end() {
        let token = sign(claims(json!({ "nonce": "n1" })), "testkey");
        assert!(verify_id_token(&token, &jwks(), &auds(), Some("n1"), 1_000).is_ok());
        let err = verify_id_token(&token, &jwks(), &auds(), Some("다른값"), 1_000).unwrap_err();
        assert!(matches!(err, VerifyError::Claims(ClaimError::Nonce)), "실제 결과: {err}");
    }

    #[test]
    fn garbage_is_rejected_without_panicking() {
        for junk in ["", "...", "not.a.token", "!!!"] {
            let err = verify_id_token(junk, &jwks(), &auds(), None, 1_000).unwrap_err();
            assert!(
                matches!(err, VerifyError::Malformed | VerifyError::UnknownKey | VerifyError::BadSignature),
                "{junk:?} → {err}"
            );
        }
    }

    #[test]
    fn an_empty_jwks_rejects_everything_rather_than_accepting_it() {
        // 제공자 응답이 비었을 때 통과시키면 그 순간이 인증 우회 창이 된다 (fail-closed).
        let token = sign(claims(json!({})), "testkey");
        let err = verify_id_token(&token, &json!({ "keys": [] }), &auds(), None, 1_000).unwrap_err();
        assert!(matches!(err, VerifyError::UnknownKey), "실제 결과: {err}");
    }

    #[test]
    fn the_client_secret_is_signed_with_es256_and_names_its_key() {
        let p8 = include_str!("../../tests/fixtures/test_ec_private.pem");
        let jwt = client_secret_jwt("TEAM123", "KEY456", "com.example.service", p8, 1_000)
            .expect("ES256 서명");
        // 헤더에 `kid` 가 없으면 Apple 이 어느 키로 검증할지 모른다 — 검증조차 시도하지 못한다.
        let header = jsonwebtoken::decode_header(&jwt).expect("헤더 파싱");
        assert_eq!(header.alg, Algorithm::ES256);
        assert_eq!(header.kid.as_deref(), Some("KEY456"));
    }

    #[test]
    fn a_broken_private_key_fails_loudly_with_a_hint() {
        // 조용히 실패하면 "Apple 로그인이 안 된다"만 남고 원인을 찾을 수 없다.
        // .env 에서 줄바꿈이 깨지는 것이 가장 흔한 사고라 메시지에 그것을 적는다.
        let err = client_secret_jwt("T", "K", "C", "이건 PEM 이 아니다", 1_000).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains(".p8"), "원인을 짚어야 한다: {msg}");
        assert!(msg.contains("줄바꿈"), "가장 흔한 사고를 적어야 한다: {msg}");
    }

    fn base64_url(bytes: &[u8]) -> String {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    }
}
