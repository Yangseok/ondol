//! Apple 로그인의 판정 규칙 (§11-1, D-137) — 순수.
//!
//! **왜 카카오·네이버·구글과 같은 트레이트에 못 들어가는가** (계획서 §11-1):
//! `OauthProvider` 는 `authorize → token → userinfo` 3단을 전제하는데 Apple 은 셋 다 어긋난다.
//! `client_secret` 이 정적 문자열이 아니라 **서명된 JWT** 이고, **userinfo 엔드포인트가 없어**
//! 사용자 정보를 `id_token` 클레임에서 뽑고, 콜백이 GET 이 아니라 **POST**(form_post)로 온다.
//! 하나뿐인 예외를 위해 공용 트레이트를 넓히면 나머지 셋이 쓰지 않는 구멍이 남는다(D-161).
//!
//! ## 여기 있는 것과 없는 것
//!
//! 서명 **검증 자체**는 `jsonwebtoken` 이 한다(RSA 검증을 손으로 쓰면 취약점을 손으로 쓰는 것이다).
//! 이 모듈은 그 앞뒤의 **판정**을 갖는다 — 어떤 키로 검증할지 고르고, 검증이 끝난 클레임을
//! 받아들일지 정한다. 그 둘이 순수해야 Apple 자격증명 없이도 테스트가 붙는다.

/// Apple 의 공개키 목록(JWKS) 주소.
pub const APPLE_JWKS_URL: &str = "https://appleid.apple.com/auth/keys";
/// Apple 이 발급한 `id_token` 의 발급자 — 이 값이 아니면 우리 토큰이 아니다.
pub const APPLE_ISSUER: &str = "https://appleid.apple.com";
/// 토큰 엔드포인트 (웹 OIDC 왕복에서 code → id_token).
pub const APPLE_TOKEN_URL: &str = "https://appleid.apple.com/auth/token";
/// 인가 엔드포인트 (웹 OIDC 왕복).
pub const APPLE_AUTHORIZE_URL: &str = "https://appleid.apple.com/auth/authorize";

/// `client_secret` JWT 의 수명. Apple 상한은 6개월이지만 **짧게 만든다** —
/// 매 요청 새로 서명하므로 길게 둘 이유가 없고, 짧으면 유출됐을 때 창이 좁다.
pub const CLIENT_SECRET_TTL_SECS: i64 = 300;

/// 시계 오차 허용치. 발급 직후의 토큰이 "미래에서 왔다"고 거부되는 것을 막는다 —
/// 우리 서버와 Apple 의 시계가 완전히 같을 이유가 없다.
pub const CLOCK_SKEW_SECS: i64 = 60;

/// JWKS 의 키 하나 (Apple 은 RSA 키를 `n`/`e` 로 준다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JwkRsa {
    pub kid: String,
    /// base64url 로 인코딩된 modulus
    pub n: String,
    /// base64url 로 인코딩된 exponent
    pub e: String,
}

/// JWKS(JSON) 에서 RSA 키만 뽑는다 (순수).
///
/// `kty != "RSA"` 나 필드가 빠진 항목은 **버린다**. Apple 이 언젠가 다른 종류의 키를 함께 주더라도
/// 우리가 검증할 수 있는 것만 남아야 한다 — 못 쓰는 키로 검증을 시도하면 정상 토큰이 거부된다.
pub fn parse_jwks(jwks: &serde_json::Value) -> Vec<JwkRsa> {
    let Some(keys) = jwks.get("keys").and_then(|k| k.as_array()) else {
        return Vec::new();
    };
    keys.iter()
        .filter(|k| k.get("kty").and_then(|v| v.as_str()) == Some("RSA"))
        .filter_map(|k| {
            let s = |field: &str| k.get(field)?.as_str().map(str::to_string);
            Some(JwkRsa { kid: s("kid")?, n: s("n")?, e: s("e")? })
        })
        .collect()
}

/// 이 토큰을 검증할 키를 고른다 (순수).
///
/// **`kid` 가 맞는 키만 쓴다.** 모든 키로 차례로 시도하는 구현을 흔히 보는데, 그러면 Apple 이
/// 키를 회전하는 동안 옛 키로 서명된 토큰이 계속 통과한다 — 회전의 뜻이 없어진다.
/// `kid` 가 없거나 목록에 없으면 `None` 이고, 호출부는 거부해야 한다(fail-closed).
pub fn select_key<'a>(keys: &'a [JwkRsa], kid: Option<&str>) -> Option<&'a JwkRsa> {
    let kid = kid?;
    keys.iter().find(|k| k.kid == kid)
}

/// 검증이 끝난 `id_token` 의 클레임 중 우리가 쓰는 것.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct AppleClaims {
    /// 발급자
    pub iss: String,
    /// 대상 — 우리 `client_id`(서비스 id 또는 앱 번들 id)여야 한다
    pub aud: String,
    /// **제공자 쪽 계정 식별자.** `user_identities.provider_uid` 에 저장되는 값이다.
    pub sub: String,
    pub exp: i64,
    #[serde(default)]
    pub email: Option<String>,
    /// Apple 이 이메일 소유를 확인했는가. 문자열("true")로 오는 경우가 있어 관대하게 받는다.
    #[serde(default)]
    pub email_verified: Option<serde_json::Value>,
    /// 앱이 요청에 심은 난스 — 재생 공격 방어
    #[serde(default)]
    pub nonce: Option<String>,
}

/// 클레임을 받아들일 수 없는 이유.
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimError {
    /// 발급자가 Apple 이 아니다
    Issuer,
    /// 우리 앱을 대상으로 발급된 토큰이 아니다
    Audience,
    Expired,
    /// 계정 식별자가 비어 있다 — 이 값 없이는 누구인지 알 수 없다
    NoSubject,
    /// 우리가 보낸 난스와 다르다(또는 없다)
    Nonce,
}

/// 검증이 끝난 클레임을 받아들일지 판정 (순수).
///
/// 서명이 맞다고 우리 토큰인 것은 아니다. Apple 이 **다른 앱에게** 발급한 토큰도 서명은 맞으므로,
/// `aud` 를 확인하지 않으면 남의 앱 토큰으로 우리 서비스에 로그인할 수 있다.
///
/// `expected_nonce` 가 `Some` 이면 반드시 일치해야 한다 — 앱이 난스를 심었다면 그것을 확인하는
/// 것이 심은 이유다. `None` 이면 확인하지 않는다(난스 없는 흐름도 있다).
pub fn accept_claims(
    c: &AppleClaims,
    expected_aud: &[String],
    expected_nonce: Option<&str>,
    now_unix: i64,
) -> Result<(), ClaimError> {
    if c.iss != APPLE_ISSUER {
        return Err(ClaimError::Issuer);
    }
    // `aud` 후보가 둘인 이유: 웹 OIDC 는 **서비스 id**, 앱 네이티브 시트는 **번들 id** 를 aud 로
    // 받는다. 하나만 허용하면 두 경로 중 하나가 반드시 막힌다.
    if !expected_aud.iter().any(|a| a == &c.aud) {
        return Err(ClaimError::Audience);
    }
    if c.exp + CLOCK_SKEW_SECS < now_unix {
        return Err(ClaimError::Expired);
    }
    if c.sub.trim().is_empty() {
        return Err(ClaimError::NoSubject);
    }
    if let Some(expected) = expected_nonce {
        // 난스가 아예 없는 토큰도 거부한다 — "확인을 요청했는데 답이 없다"는 통과 사유가 아니다.
        if c.nonce.as_deref() != Some(expected) {
            return Err(ClaimError::Nonce);
        }
    }
    Ok(())
}

/// 이메일을 회원 정보로 쓸 수 있는가 (순수).
///
/// Apple 은 **가려진 이메일**(`@privaterelay.appleid.com`)을 줄 수 있고, 첫 로그인에만 이메일을
/// 준다. 확인되지 않은 이메일을 저장하면 그 주소로 보내는 메일이 남에게 갈 수 있다.
pub fn usable_email(c: &AppleClaims) -> Option<String> {
    let email = c.email.as_deref()?.trim();
    if email.is_empty() {
        return None;
    }
    // `true`(bool) 와 `"true"`(문자열) 를 모두 받는다 — Apple 이 둘 다 보낸 이력이 있다.
    let verified = match c.email_verified.as_ref() {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::String(s)) => s == "true",
        // 값이 없으면 확인되지 않은 것으로 본다(fail-closed).
        _ => false,
    };
    verified.then(|| email.to_string())
}

/// `client_secret` JWT 의 클레임 (순수 생성) — Apple 규격.
///
/// `sub` 가 `client_id` 인 것이 특이한 지점이다: 이 JWT 는 **우리가 우리 자신을 증명**하는 것이라
/// 발급자와 대상이 우리와 Apple 이다.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ClientSecretClaims {
    /// 팀 id
    pub iss: String,
    pub iat: i64,
    pub exp: i64,
    /// 항상 Apple
    pub aud: String,
    /// 서비스 id (= client_id)
    pub sub: String,
}

/// `client_secret` 클레임 생성 (순수).
pub fn client_secret_claims(team_id: &str, client_id: &str, now_unix: i64) -> ClientSecretClaims {
    ClientSecretClaims {
        iss: team_id.to_string(),
        iat: now_unix,
        exp: now_unix + CLIENT_SECRET_TTL_SECS,
        aud: APPLE_ISSUER.to_string(),
        sub: client_id.to_string(),
    }
}

/// JWT 헤더에서 `kid` 만 꺼낸다 (순수) — 서명 검증 **전에** 키를 골라야 하므로 필요하다.
///
/// 서명 전 헤더를 읽는 것은 안전하다: 여기서 얻은 `kid` 로 **공개키를 고르는 데만** 쓰고,
/// 그 키로 서명이 맞지 않으면 거부한다. 헤더의 다른 주장(예: `alg`)은 믿지 않는다 —
/// 알고리즘을 토큰이 정하게 두면 `alg: none` 류의 우회가 열린다.
pub fn peek_kid(token: &str) -> Option<String> {
    let header_b64 = token.split('.').next()?;
    let bytes = base64_url_decode(header_b64)?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v.get("kid")?.as_str().map(str::to_string)
}

/// base64url(패딩 없음) 디코드 — JWT 의 각 조각이 이 인코딩이다.
fn base64_url_decode(s: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn claims() -> AppleClaims {
        AppleClaims {
            iss: APPLE_ISSUER.to_string(),
            aud: "com.example.app".to_string(),
            sub: "001234.abcdef".to_string(),
            exp: 2_000,
            email: None,
            email_verified: None,
            nonce: None,
        }
    }

    fn auds() -> Vec<String> {
        vec!["com.example.app".to_string(), "com.example.service".to_string()]
    }

    #[test]
    fn a_token_issued_to_another_app_is_rejected_even_though_the_signature_is_valid() {
        // Apple 이 다른 앱에 발급한 토큰도 서명은 맞다 — aud 를 보지 않으면 남의 앱 토큰으로
        // 우리 서비스에 로그인할 수 있다.
        let mut c = claims();
        c.aud = "com.attacker.app".to_string();
        assert_eq!(accept_claims(&c, &auds(), None, 1_000), Err(ClaimError::Audience));
    }

    #[test]
    fn both_the_bundle_id_and_the_service_id_are_accepted() {
        // 앱 네이티브 시트는 **번들 id**, 웹 OIDC 는 **서비스 id** 를 aud 로 받는다.
        // 하나만 허용하면 두 경로 중 하나가 반드시 막힌다.
        let mut c = claims();
        assert!(accept_claims(&c, &auds(), None, 1_000).is_ok());
        c.aud = "com.example.service".to_string();
        assert!(accept_claims(&c, &auds(), None, 1_000).is_ok());
    }

    #[test]
    fn only_apple_may_issue_these_tokens() {
        let mut c = claims();
        c.iss = "https://evil.example.com".to_string();
        assert_eq!(accept_claims(&c, &auds(), None, 1_000), Err(ClaimError::Issuer));
    }

    #[test]
    fn expiry_is_honoured_but_a_little_clock_skew_is_forgiven() {
        let c = claims(); // exp = 2000
        assert!(accept_claims(&c, &auds(), None, 2_000).is_ok(), "만료 시각 자체는 유효");
        assert!(
            accept_claims(&c, &auds(), None, 2_000 + CLOCK_SKEW_SECS).is_ok(),
            "허용 오차 안에서는 통과 — 우리 시계와 Apple 시계가 같을 이유가 없다"
        );
        assert_eq!(
            accept_claims(&c, &auds(), None, 2_000 + CLOCK_SKEW_SECS + 1),
            Err(ClaimError::Expired),
        );
    }

    #[test]
    fn a_token_without_a_subject_identifies_nobody() {
        let mut c = claims();
        c.sub = "   ".to_string();
        assert_eq!(accept_claims(&c, &auds(), None, 1_000), Err(ClaimError::NoSubject));
    }

    #[test]
    fn a_requested_nonce_must_actually_match() {
        let mut c = claims();
        // 난스를 요청했는데 토큰에 없으면 거부한다 — "답이 없다"는 통과 사유가 아니다.
        assert_eq!(accept_claims(&c, &auds(), Some("n1"), 1_000), Err(ClaimError::Nonce));
        c.nonce = Some("다른값".to_string());
        assert_eq!(accept_claims(&c, &auds(), Some("n1"), 1_000), Err(ClaimError::Nonce));
        c.nonce = Some("n1".to_string());
        assert!(accept_claims(&c, &auds(), Some("n1"), 1_000).is_ok());
    }

    #[test]
    fn a_nonce_in_the_token_is_ignored_when_we_did_not_ask_for_one() {
        // 난스 없는 흐름도 있다 — 우리가 요청하지 않았다면 토큰의 값은 판정 근거가 아니다.
        let mut c = claims();
        c.nonce = Some("우리가 모르는 값".to_string());
        assert!(accept_claims(&c, &auds(), None, 1_000).is_ok());
    }

    #[test]
    fn unverified_email_is_not_stored() {
        // 확인되지 않은 주소를 저장하면 그 주소로 보내는 메일이 남에게 갈 수 있다.
        let mut c = claims();
        c.email = Some("a@example.com".to_string());
        assert_eq!(usable_email(&c), None, "email_verified 가 없으면 쓰지 않는다");
        c.email_verified = Some(json!(false));
        assert_eq!(usable_email(&c), None);
    }

    #[test]
    fn email_verified_arrives_as_both_a_bool_and_a_string() {
        // Apple 이 두 형태를 모두 보낸 이력이 있다 — 한쪽만 받으면 정상 가입이 이메일을 잃는다.
        let mut c = claims();
        c.email = Some("a@example.com".to_string());
        c.email_verified = Some(json!(true));
        assert_eq!(usable_email(&c).as_deref(), Some("a@example.com"));
        c.email_verified = Some(json!("true"));
        assert_eq!(usable_email(&c).as_deref(), Some("a@example.com"));
    }

    #[test]
    fn an_empty_email_is_the_same_as_no_email() {
        let mut c = claims();
        c.email = Some("   ".to_string());
        c.email_verified = Some(json!(true));
        assert_eq!(usable_email(&c), None);
    }

    #[test]
    fn only_the_key_named_by_kid_is_used() {
        // 모든 키로 차례로 시도하면 Apple 이 키를 회전하는 동안 옛 키로 서명된 토큰이
        // 계속 통과한다 — 회전의 뜻이 없어진다.
        let keys = vec![
            JwkRsa { kid: "k1".into(), n: "n1".into(), e: "AQAB".into() },
            JwkRsa { kid: "k2".into(), n: "n2".into(), e: "AQAB".into() },
        ];
        assert_eq!(select_key(&keys, Some("k2")).map(|k| k.n.as_str()), Some("n2"));
        assert!(select_key(&keys, Some("없는키")).is_none(), "목록에 없으면 거부(fail-closed)");
        assert!(select_key(&keys, None).is_none(), "kid 가 없으면 고를 수 없다");
    }

    #[test]
    fn jwks_parsing_drops_keys_we_cannot_use() {
        let jwks = json!({ "keys": [
            { "kty": "RSA", "kid": "ok", "n": "abc", "e": "AQAB" },
            // 종류가 다른 키 — 우리 검증기가 쓸 수 없다
            { "kty": "EC", "kid": "ec", "x": "1", "y": "2" },
            // 필드가 빠진 RSA 키 — 못 쓰는 키로 검증을 시도하면 정상 토큰이 거부된다
            { "kty": "RSA", "kid": "broken", "e": "AQAB" },
        ]});
        let keys = parse_jwks(&jwks);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].kid, "ok");
    }

    #[test]
    fn a_jwks_without_keys_yields_nothing_rather_than_panicking() {
        // 제공자 응답이 어긋나도 서버가 죽지 않아야 한다 — 빈 목록이면 `select_key` 가 거부한다.
        assert!(parse_jwks(&json!({})).is_empty());
        assert!(parse_jwks(&json!({ "keys": "문자열" })).is_empty());
        assert!(parse_jwks(&json!(null)).is_empty());
    }

    #[test]
    fn kid_is_read_from_the_header_before_verification() {
        // {"alg":"RS256","kid":"AIDOPK1"} 를 base64url 로.
        let header = "eyJhbGciOiJSUzI1NiIsImtpZCI6IkFJRE9QSzEifQ";
        let token = format!("{header}.payload.signature");
        assert_eq!(peek_kid(&token).as_deref(), Some("AIDOPK1"));
    }

    #[test]
    fn a_malformed_token_has_no_kid_rather_than_crashing() {
        assert!(peek_kid("").is_none());
        assert!(peek_kid("!!!not-base64!!!").is_none());
        // 헤더는 읽히지만 kid 가 없는 경우 — {"alg":"none"}
        assert!(peek_kid("eyJhbGciOiJub25lIn0.p.s").is_none());
    }

    #[test]
    fn client_secret_proves_us_to_apple_so_apple_is_the_audience() {
        let c = client_secret_claims("TEAM123", "com.example.service", 1_000);
        assert_eq!(c.iss, "TEAM123", "발급자는 우리 팀");
        assert_eq!(c.aud, APPLE_ISSUER, "대상은 Apple");
        // `sub` 가 client_id 인 것이 특이한 지점이다 — 우리가 우리 자신을 증명하는 JWT 다.
        assert_eq!(c.sub, "com.example.service");
        assert_eq!(c.iat, 1_000);
        assert_eq!(c.exp, 1_000 + CLIENT_SECRET_TTL_SECS);
    }

    /// Apple 상한은 6개월이지만 짧게 만든다 — 매 요청 새로 서명하므로 길게 둘 이유가 없고,
    /// 짧으면 유출됐을 때 창이 좁다. 상수이므로 **컴파일 타임에** 막는다 (D-195 와 같은 이유).
    const _: () = assert!(CLIENT_SECRET_TTL_SECS <= 3_600);
}
