//! OAuth2 사용자 위임 · OpenID Connect 로그인 판정 (D-304).
//!
//! Ondol 을 **로그인 제공자**로 쓰는 외부 앱(위키·사내 도구 등)을 위한 순수 규칙이다.
//! - 표준 신원 스코프(`openid profile email`)의 부여
//! - 앱별 "로그인 허용 그룹" 판정 (D-048 그룹을 그대로 쓴다 — 새 개념이 아니다)
//! - userinfo 에 응할 회원 상태와 스코프별 클레임 (OIDC Core 1.0 §5.3·§5.4)
//! - 관리자가 입력한 redirect_uri 목록 검증 (RFC 6749 §3.1.2)
//!
//! DB·HTTP 를 모른다 — 핸들러가 값을 읽어 넘기고 결과대로 응답한다.

use serde::Serialize;

use crate::domain::member::MemberAuthState;

/// OIDC 표준 신원 스코프 (OIDC Core 1.0 §5.4).
///
/// 앱별 허용 스코프(`api_clients.scopes`)에 적지 않아도 **사용자 위임(authorize)에서는 항상 부여**한다.
/// 이 스코프가 내주는 것은 **동의하는 그 회원 자신의** 식별자·이름·이메일뿐이고, 동의 화면에서
/// 본인이 직접 허락한다 — 남의 데이터가 섞이는 채팅(D-207)과 달리 승인 단계가 지킬 것이 없다.
/// 앱 토큰(client_credentials)에는 "나"가 없으므로 부여하지 않는다.
pub const IDENTITY_SCOPES: [&str; 3] = ["openid", "profile", "email"];

pub fn is_identity_scope(s: &str) -> bool {
    IDENTITY_SCOPES.contains(&s)
}

/// 사용자 위임에서 실제로 부여할 스코프 — 요청 순서를 지키고 중복을 지운다.
///
/// 앱에 허용된 스코프이거나 신원 스코프인 것만 남긴다. 모르는 스코프는 조용히 뺀다
/// (RFC 6749 §3.3: 서버는 요청과 다른 범위를 부여할 수 있고, 응답의 `scope` 로 알린다).
pub fn delegated_scopes(requested: &str, granted: &str) -> Vec<String> {
    let granted: Vec<&str> = granted.split_whitespace().collect();
    let mut out: Vec<String> = Vec::new();
    for s in requested.split_whitespace() {
        if (granted.contains(&s) || is_identity_scope(s)) && !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    }
    out
}

/// 앱의 로그인 허용 그룹 판정.
///
/// - 허용 그룹이 **비어 있으면 제한 없음**(기존 동작 그대로).
/// - 아니면 회원이 그 그룹 중 **하나 이상**에 속해야 한다.
/// - 슈퍼관리자(`is_admin`)도 예외가 아니다 — "지정한 회원만"이 요구이고, 관리자라도
///   그룹에 넣는 한 번의 동작으로 명시적으로 들어오게 한다.
pub fn login_group_allowed(allowed_groups: &[i64], member_groups: &[i64]) -> bool {
    allowed_groups.is_empty() || allowed_groups.iter().any(|g| member_groups.contains(g))
}

/// userinfo 를 거부하는 회원 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserinfoDenied {
    /// 정지된 회원 — 로그인 자체가 막힌다(`LoginError::Blocked`).
    Blocked,
    /// 탈퇴 유예 중 — 로그인 대신 복구 의사를 묻는 상태(D-175). 외부 앱에 신원을 내주지 않는다.
    Withdrawing,
    /// 휴면 — 사이트에 직접 로그인해야 깨어난다. userinfo 호출이 휴면을 풀어서는 안 된다.
    Dormant,
    /// 이메일 미인증 — 비밀번호 로그인이 막히는 상태. 외부 앱은 이메일로 계정을 잇는 경우가
    /// 많아(Outline 등), 확인되지 않은 이메일을 신원으로 내주면 남의 계정에 이어질 수 있다.
    EmailUnverified,
}

/// userinfo 에 응할 수 있는 회원 상태인가 — 기존 로그인 규칙(`evaluate_login`)과 같은 순서로 거른다.
pub fn userinfo_access(st: &MemberAuthState) -> Result<(), UserinfoDenied> {
    if st.is_blocked {
        return Err(UserinfoDenied::Blocked);
    }
    if st.is_withdrawing {
        return Err(UserinfoDenied::Withdrawing);
    }
    if st.is_dormant {
        return Err(UserinfoDenied::Dormant);
    }
    if !st.email_verified {
        return Err(UserinfoDenied::EmailUnverified);
    }
    Ok(())
}

/// userinfo 응답 (OIDC Core 1.0 §5.3.2). 스코프에 없는 클레임은 키째 빠진다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UserinfoClaims {
    pub sub: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email_verified: Option<bool>,
}

/// userinfo 에 실을 회원 값.
pub struct UserinfoSubject<'a> {
    pub user_id: i64,
    pub username: &'a str,
    pub nickname: &'a str,
    pub email: &'a str,
    pub email_verified: bool,
}

/// 토큰 스코프에 맞춰 클레임을 고른다. `openid` 가 없으면 `None` — userinfo 는 OIDC 요청으로
/// 받은 토큰에만 응한다(OIDC Core 1.0 §5.3). `sub` 은 바뀌지 않는 회원 id 다(아이디·이메일은 바뀔 수 있다).
pub fn userinfo_claims(scopes: &[&str], s: &UserinfoSubject<'_>) -> Option<UserinfoClaims> {
    if !scopes.contains(&"openid") {
        return None;
    }
    let profile = scopes.contains(&"profile");
    let email = scopes.contains(&"email") && !s.email.trim().is_empty();
    Some(UserinfoClaims {
        sub: s.user_id.to_string(),
        name: profile.then(|| s.nickname.to_string()),
        preferred_username: profile.then(|| s.username.to_string()),
        email: email.then(|| s.email.trim().to_string()),
        email_verified: email.then_some(s.email_verified),
    })
}

/// 관리자가 입력한 redirect_uri 목록(공백·줄바꿈 구분)을 검증해 정규화한다.
///
/// RFC 6749 §3.1.2: 절대 URI 이고 프래그먼트가 없어야 한다. 스킴은 https 만 받고, `http` 는
/// 루프백(`localhost`·`127.0.0.1`·`[::1]`)에만 연다 — 평문 구간에서 code·state 가 새지 않게
/// (RFC 6749 §3.1.2.1, RFC 9700 §2.1). `javascript:` 같은 스킴은 열지 않는다.
/// URL 파서 의존성을 들이지 않으려고 이 세 조건만 직접 본다.
/// 비교는 동의 화면에서 **정확 일치**로 하므로(D-059) 여기서 주소를 바꾸지 않는다.
/// 잘못된 첫 항목을 `Err` 로 돌려준다.
pub fn parse_redirect_uris(text: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split_whitespace() {
        let (rest, tls) = match raw.strip_prefix("https://") {
            Some(r) => (Some(r), true),
            None => (raw.strip_prefix("http://"), false),
        };
        let ok = rest.is_some_and(|r| {
            // authority = 첫 '/', '?' 앞까지. 사용자정보(`user@`)는 피싱용 주소에 쓰이므로 받지 않는다.
            // `\` 는 브라우저(WHATWG)가 '/' 로 읽어 화면에 보이는 호스트와 실제 호스트가 갈린다.
            let authority = r.split(['/', '?']).next().unwrap_or("");
            let (host, port) = match authority.rsplit_once(':') {
                // IPv6 리터럴(`[::1]`)의 콜론은 포트 구분자가 아니다
                Some((h, p)) if !p.contains(']') => (h, Some(p)),
                _ => (authority, None),
            };
            let port_ok = port.is_none_or(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
            let loopback = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
            !host.is_empty()
                && port_ok
                && (tls || loopback)
                && !authority.contains(['@', '\\'])
                && !raw.contains('#')
                && !raw.chars().any(char::is_control)
        });
        if !ok {
            return Err(raw.to_string());
        }
        if !out.iter().any(|x| x == raw) {
            out.push(raw.to_string());
        }
    }
    Ok(out)
}

/// `Authorization: Basic` 클라이언트 인증을 푼다 (RFC 6749 §2.3.1, `client_secret_basic`).
///
/// 인가 서버는 이 방식을 **반드시** 받아야 한다(MUST). 많은 OAuth 라이브러리가 본문 대신 이 헤더로
/// 자격을 보낸다. client_id·secret 은 base64 전에 form-urlencoded 되어 있으므로 되돌린다.
pub fn parse_basic_client_auth(header: &str) -> Option<(String, String)> {
    use base64::Engine;
    let (scheme, rest) = header.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let raw = base64::engine::general_purpose::STANDARD.decode(rest.trim()).ok()?;
    let raw = String::from_utf8(raw).ok()?;
    let (id, secret) = raw.split_once(':')?;
    let unform = |v: &str| {
        percent_encoding::percent_decode_str(&v.replace('+', " "))
            .decode_utf8()
            .ok()
            .map(|c| c.into_owned())
    };
    let (id, secret) = (unform(id)?, unform(secret)?);
    (!id.is_empty()).then_some((id, secret))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st() -> MemberAuthState {
        MemberAuthState { is_blocked: false, email_verified: true, is_dormant: false, is_withdrawing: false }
    }

    fn subject() -> UserinfoSubject<'static> {
        UserinfoSubject { user_id: 42, username: "kim", nickname: "김직원", email: "kim@example.com", email_verified: true }
    }

    #[test]
    fn identity_scopes_pass_even_when_app_did_not_list_them() {
        assert_eq!(delegated_scopes("openid profile email", ""), vec!["openid", "profile", "email"]);
    }

    #[test]
    fn delegated_scopes_keep_granted_drop_unknown_and_dedupe() {
        assert_eq!(
            delegated_scopes("openid board:write shop:order openid email", "board:read board:write"),
            vec!["openid", "board:write", "email"],
        );
        assert!(delegated_scopes("", "board:read").is_empty(), "요청이 없으면 부여도 없다");
    }

    #[test]
    fn empty_allowed_groups_means_no_restriction() {
        assert!(login_group_allowed(&[], &[]));
        assert!(login_group_allowed(&[], &[3]));
    }

    #[test]
    fn restricted_app_needs_membership_in_any_allowed_group() {
        assert!(login_group_allowed(&[7, 9], &[2, 9]));
        assert!(!login_group_allowed(&[7, 9], &[2, 3]));
        assert!(!login_group_allowed(&[7], &[]), "그룹이 없는 회원은 거부");
    }

    #[test]
    fn userinfo_follows_login_rules() {
        assert_eq!(userinfo_access(&st()), Ok(()));
        assert_eq!(userinfo_access(&MemberAuthState { is_blocked: true, ..st() }), Err(UserinfoDenied::Blocked));
        assert_eq!(
            userinfo_access(&MemberAuthState { is_withdrawing: true, ..st() }),
            Err(UserinfoDenied::Withdrawing)
        );
        assert_eq!(userinfo_access(&MemberAuthState { is_dormant: true, ..st() }), Err(UserinfoDenied::Dormant));
        assert_eq!(
            userinfo_access(&MemberAuthState { email_verified: false, ..st() }),
            Err(UserinfoDenied::EmailUnverified)
        );
        // 차단이 가장 먼저 — 로그인 판정과 같은 순서
        let all_bad = MemberAuthState { is_blocked: true, email_verified: false, is_dormant: true, is_withdrawing: true };
        assert_eq!(userinfo_access(&all_bad), Err(UserinfoDenied::Blocked));
    }

    #[test]
    fn userinfo_requires_openid_scope() {
        assert_eq!(userinfo_claims(&["profile", "email"], &subject()), None);
    }

    #[test]
    fn userinfo_claims_follow_scopes() {
        let only_openid = userinfo_claims(&["openid"], &subject()).unwrap();
        assert_eq!(only_openid.sub, "42");
        assert_eq!(only_openid.email, None);
        assert_eq!(only_openid.name, None);

        let full = userinfo_claims(&["openid", "profile", "email"], &subject()).unwrap();
        assert_eq!(full.name.as_deref(), Some("김직원"));
        assert_eq!(full.preferred_username.as_deref(), Some("kim"));
        assert_eq!(full.email.as_deref(), Some("kim@example.com"));
        assert_eq!(full.email_verified, Some(true));

        let json = serde_json::to_value(&only_openid).unwrap();
        assert_eq!(json, serde_json::json!({ "sub": "42" }), "없는 클레임은 키째 빠진다");
    }

    #[test]
    fn blank_email_is_omitted_not_sent_empty() {
        let s = UserinfoSubject { email: "  ", ..subject() };
        let c = userinfo_claims(&["openid", "email"], &s).unwrap();
        assert_eq!(c.email, None);
        assert_eq!(c.email_verified, None);
    }

    #[test]
    fn basic_client_auth_is_decoded_and_unformencoded() {
        use base64::Engine;
        let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        assert_eq!(
            parse_basic_client_auth(&format!("Basic {}", b64("rbc_1:rbs_2"))),
            Some(("rbc_1".to_string(), "rbs_2".to_string()))
        );
        assert_eq!(
            parse_basic_client_auth(&format!("basic {}", b64("my+id:se%3Acret"))),
            Some(("my id".to_string(), "se:cret".to_string())),
            "스킴은 대소문자 무시, 값은 form-urlencoded 를 되돌린다"
        );
        assert_eq!(parse_basic_client_auth(&format!("Bearer {}", b64("a:b"))), None);
        assert_eq!(parse_basic_client_auth(&format!("Basic {}", b64("no-colon"))), None);
        assert_eq!(parse_basic_client_auth(&format!("Basic {}", b64(":secret"))), None, "빈 client_id");
        assert_eq!(parse_basic_client_auth("Basic %%%"), None, "base64 아님");
    }

    #[test]
    fn redirect_uris_are_absolute_http_without_fragment() {
        assert_eq!(
            parse_redirect_uris("https://wiki.example.com/auth/oidc.callback\n http://localhost:3000/cb  https://wiki.example.com/auth/oidc.callback"),
            Ok(vec![
                "https://wiki.example.com/auth/oidc.callback".to_string(),
                "http://localhost:3000/cb".to_string(),
            ]),
        );
        assert_eq!(parse_redirect_uris(""), Ok(vec![]));
        assert_eq!(parse_redirect_uris("/relative/cb"), Err("/relative/cb".to_string()));
        assert_eq!(parse_redirect_uris("javascript:alert(1)"), Err("javascript:alert(1)".to_string()));
        assert_eq!(parse_redirect_uris("https://a.example/cb#x"), Err("https://a.example/cb#x".to_string()));
        assert_eq!(parse_redirect_uris("https:///cb"), Err("https:///cb".to_string()), "호스트 없음");
        assert_eq!(
            parse_redirect_uris("https://good.example@evil.example/cb"),
            Err("https://good.example@evil.example/cb".to_string()),
            "사용자정보로 호스트를 가리는 주소"
        );
        assert_eq!(
            parse_redirect_uris("http://wiki.example/cb"),
            Err("http://wiki.example/cb".to_string()),
            "평문 http 는 루프백만"
        );
        assert!(parse_redirect_uris("http://127.0.0.1:8080/cb http://[::1]/cb").is_ok(), "루프백 http 허용");
        assert!(parse_redirect_uris("https://[2001:db8::1]:8443/cb").is_ok(), "IPv6 리터럴 + 포트");
        assert_eq!(
            parse_redirect_uris("https://evil.example\\good.example/cb"),
            Err("https://evil.example\\good.example/cb".to_string()),
            "역슬래시로 호스트를 가리는 주소"
        );
        assert_eq!(parse_redirect_uris("https://a.example:abc/cb"), Err("https://a.example:abc/cb".to_string()), "숫자 아닌 포트");
    }
}
