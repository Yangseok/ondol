//! 앱 로그인의 판정 규칙 (§11-1, D-137) — 순수.
//!
//! 웹 로그인(`handlers/user/session.rs`)과 **판정을 공유하지 못하는 지점**만 여기 모은다.
//! 자격 검증·휴면·탈퇴 유예는 이미 [`crate::domain::member`] 가 정하고 앱도 그것을 그대로 쓴다 —
//! 정책이 웹과 앱으로 갈리면 어느 쪽이 회사의 정책인지 아무도 답하지 못하게 된다(D-175 의 교훈).
//!
//! 갈리는 것은 **캡차를 어떻게 주고받는가** 하나다. 웹은 문제와 정답을 세션에 두지만
//! (`security::captcha::CAPTCHA_KEY`) 앱에는 세션이 없다 — Bearer 토큰으로 다니기 때문이다.
//! 그래서 챌린지를 `id` 로 묶어 서버가 보관하고, 답을 보낼 때 그 id 를 함께 받는다.

/// 이 횟수만큼 실패하면 다음 시도에 캡차를 요구한다.
///
/// [`crate::domain::throttle::MAX_FAILS`] 보다 **작아야** 뜻이 있다. 잠금과 같거나 크면
/// 캡차를 볼 기회 없이 바로 잠기고, 사람은 "왜 잠겼는지" 모른 채 15분을 기다린다.
/// 캡차는 잠금 **앞에 두는 완충**이다 — 스크립트에는 비싸고 사람에게는 싸다.
pub const CAPTCHA_AFTER_FAILS: i32 = 2;

/// 챌린지 유효 시간(초). 짧게 두는 이유: 발급만 해 놓고 쌓아 두는 것을 막는다.
/// 사람이 문제를 읽고 답하는 데 5분은 넉넉하다.
pub const CHALLENGE_TTL_SECS: i64 = 5 * 60;

/// 지금 시도에 캡차가 필요한가 (순수).
///
/// `fails` 는 `(IP, 아이디)` 키의 누적 실패 수다 — [`crate::domain::throttle`] 과 같은 축을 쓴다.
/// 축이 달라지면 "잠기기 전에 캡차"라는 순서가 깨진다.
pub fn captcha_required(fails: i32) -> bool {
    fails >= CAPTCHA_AFTER_FAILS
}

/// 챌린지를 지금 쓸 수 있는가 (순수).
#[derive(Debug, PartialEq, Eq)]
pub enum ChallengeState {
    Usable,
    /// 이미 한 번 검증에 쓰였다 — 맞았든 틀렸든.
    Consumed,
    Expired,
}

/// 챌린지 상태 판정 (순수).
///
/// **한 번 쓰면 끝이다 — 틀려도 끝이다.** 틀린 답에 같은 문제를 다시 주면 공격자가 한 문제를
/// 붙잡고 답을 전수로 밀어 넣을 수 있다(산술은 후보가 18개뿐이다). 그리고 사용자 쪽에서도,
/// 같은 문제가 다시 오면 화면이 "내가 답을 고쳤는지"를 알 수 없다.
pub fn challenge_state(used: bool, issued_at_unix: i64, now_unix: i64) -> ChallengeState {
    if used {
        return ChallengeState::Consumed;
    }
    if now_unix.saturating_sub(issued_at_unix) >= CHALLENGE_TTL_SECS {
        return ChallengeState::Expired;
    }
    ChallengeState::Usable
}

/// 캡차 정답 대조 (순수) — 종류마다 "같다"의 뜻이 다르다.
///
/// - `arithmetic`: **수로 비교**한다. `" 7 "`·`"07"` 은 7 과 같다 — 사람이 공백이나 앞자리 0을
///   넣었다고 틀렸다고 하면, 맞힌 사람을 틀렸다고 하는 것이다.
/// - `image`: 대소문자를 구분하지 않는다. 왜곡된 글자의 대소문자를 사람이 판별할 수는 없다.
/// - `turnstile`: 여기서 판정하지 않는다 — Cloudflare 왕복이 필요하므로 순수 함수의 일이 아니다.
pub fn answer_matches(kind: &str, expected: &str, given: &str) -> bool {
    match kind {
        "arithmetic" => match (expected.trim().parse::<i64>(), given.trim().parse::<i64>()) {
            (Ok(a), Ok(b)) => a == b,
            // 기대값이 수가 아니면 데이터가 깨진 것이다 — 통과시키지 않는다(fail-closed).
            _ => false,
        },
        "image" => !expected.trim().is_empty() && expected.trim().eq_ignore_ascii_case(given.trim()),
        _ => false,
    }
}

/// 1st-party 클라이언트만 이 경로를 쓸 수 있는 이유의 판정 (순수).
///
/// `POST /auth/login` 은 **아이디와 비밀번호를 받는다.** 아무 등록 앱에나 열어 주면 서드파티가
/// 우리 회원의 비밀번호를 직접 받게 되고, 그것은 OAuth 를 둔 이유를 정면으로 무너뜨린다
/// (그래서 이것은 ROPC 가 아니다 — 우리 앱 하나에만 열린 문이다).
#[derive(Debug, PartialEq, Eq)]
pub enum ClientVerdict {
    Allowed,
    /// 등록은 되어 있으나 우리 앱이 아니다.
    NotFirstParty,
    Disabled,
}

/// 클라이언트 판정 (순수).
///
/// **비활성 판정이 먼저다.** 정지된 1st-party 앱에 `not_first_party` 를 주면 운영자가
/// "왜 우리 앱이 서드파티냐"를 쫓느라 정지 사실을 못 본다 — 원인과 다른 증상을 보이면 안 된다.
pub fn verify_client(is_active: bool, first_party: bool) -> ClientVerdict {
    if !is_active {
        return ClientVerdict::Disabled;
    }
    if !first_party {
        return ClientVerdict::NotFirstParty;
    }
    ClientVerdict::Allowed
}

/// 앱에 줄 스코프 (순수) — 클라이언트에 **승인된 것 안에서만** 고른다.
///
/// 요청을 그대로 믿지 않는 이유: 앱 번들은 뜯어볼 수 있으므로 요청 스코프는 사용자가 고칠 수
/// 있는 값이다. 승인 목록은 서버에만 있다.
pub fn grant_scopes(granted: &str, requested: &str) -> String {
    let granted: Vec<&str> = granted.split_whitespace().collect();
    if requested.trim().is_empty() {
        return granted.join(" ");
    }
    requested
        .split_whitespace()
        .filter(|s| granted.contains(s))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::throttle::MAX_FAILS;

    /// 캡차가 잠금보다 늦으면 사람은 캡차를 볼 기회 없이 잠긴다 — 완충이 완충이 아니게 된다.
    ///
    /// **컴파일 타임에 막는다**: 두 임계는 상수이므로 어긋난 값이 빌드를 통과할 이유가 없다.
    /// 테스트로 두면 테스트를 돌리기 전까지 잘못된 바이너리가 존재할 수 있다.
    const _: () = assert!(CAPTCHA_AFTER_FAILS < MAX_FAILS);

    #[test]
    fn captcha_comes_before_the_lockout_not_after() {
        assert!(!captcha_required(0), "첫 시도에는 캡차를 요구하지 않는다");
        assert!(!captcha_required(CAPTCHA_AFTER_FAILS - 1));
        assert!(captcha_required(CAPTCHA_AFTER_FAILS), "임계 도달 즉시 요구");
        assert!(captcha_required(MAX_FAILS), "잠금 직전까지 계속 요구");
    }

    #[test]
    fn challenge_is_single_use_even_when_the_answer_was_wrong() {
        // 틀린 답에 같은 문제를 다시 주면 산술은 후보가 18개뿐이라 전수로 뚫린다.
        assert_eq!(challenge_state(false, 1_000, 1_000), ChallengeState::Usable);
        assert_eq!(challenge_state(true, 1_000, 1_000), ChallengeState::Consumed);
    }

    #[test]
    fn challenge_expires_and_expiry_beats_nothing_but_consumption() {
        assert_eq!(
            challenge_state(false, 1_000, 1_000 + CHALLENGE_TTL_SECS - 1),
            ChallengeState::Usable,
            "창 안에서는 유효"
        );
        assert_eq!(
            challenge_state(false, 1_000, 1_000 + CHALLENGE_TTL_SECS),
            ChallengeState::Expired,
            "경계에서 만료"
        );
        // 이미 쓴 챌린지는 만료 여부를 따지지 않는다 — 둘 다 못 쓰지만 원인이 다르다.
        assert_eq!(
            challenge_state(true, 1_000, 1_000 + CHALLENGE_TTL_SECS * 10),
            ChallengeState::Consumed,
        );
    }

    #[test]
    fn clock_going_backwards_does_not_revive_an_expired_challenge() {
        // saturating_sub 라 음수 경과가 되지 않는다 — 만료된 챌린지가 되살아나면 TTL 이 없는 것과 같다.
        assert_eq!(challenge_state(false, 2_000, 1_000), ChallengeState::Usable);
    }

    #[test]
    fn arithmetic_answers_compare_as_numbers_not_strings() {
        assert!(answer_matches("arithmetic", "7", "7"));
        assert!(answer_matches("arithmetic", "7", " 7 "), "공백은 답을 틀리게 만들지 않는다");
        assert!(answer_matches("arithmetic", "7", "07"), "앞자리 0 도 7 이다");
        assert!(!answer_matches("arithmetic", "7", "8"));
        assert!(!answer_matches("arithmetic", "7", ""));
        assert!(!answer_matches("arithmetic", "7", "일곱"), "수가 아니면 틀림");
    }

    #[test]
    fn broken_expected_value_fails_closed() {
        // 저장된 정답이 수가 아니면 데이터가 깨진 것이다 — 아무 답이나 통과시키면 캡차가 사라진다.
        assert!(!answer_matches("arithmetic", "", "7"));
        assert!(!answer_matches("arithmetic", "abc", "abc"));
        assert!(!answer_matches("image", "", ""), "빈 코드는 빈 답과 같지 않다");
    }

    #[test]
    fn image_codes_ignore_case_because_people_cannot_tell() {
        assert!(answer_matches("image", "AB3CD", "ab3cd"));
        assert!(answer_matches("image", "AB3CD", " Ab3Cd "));
        assert!(!answer_matches("image", "AB3CD", "AB3C"));
    }

    #[test]
    fn turnstile_is_not_decided_here() {
        // 네트워크 왕복이 필요하므로 순수 함수가 판정하면 안 된다 — 항상 거짓이어야
        // 호출부가 "여기서 끝내면 안 된다"는 것을 잊지 못한다.
        assert!(!answer_matches("turnstile", "anything", "anything"));
        assert!(!answer_matches("없는종류", "x", "x"));
    }

    #[test]
    fn disabled_client_reports_being_disabled_not_being_third_party() {
        // 원인과 다른 증상을 보이면 운영자가 엉뚱한 곳을 쫓는다.
        assert_eq!(verify_client(false, true), ClientVerdict::Disabled);
        assert_eq!(verify_client(false, false), ClientVerdict::Disabled);
        assert_eq!(verify_client(true, false), ClientVerdict::NotFirstParty);
        assert_eq!(verify_client(true, true), ClientVerdict::Allowed);
    }

    #[test]
    fn requested_scopes_cannot_exceed_what_was_granted() {
        // 앱 번들은 뜯어볼 수 있다 — 요청 스코프는 사용자가 고칠 수 있는 값이다.
        assert_eq!(grant_scopes("chat:read chat:write", "chat:read"), "chat:read");
        assert_eq!(grant_scopes("chat:read", "chat:read chat:write"), "chat:read");
        assert_eq!(grant_scopes("chat:read", "admin:all"), "");
    }

    #[test]
    fn empty_request_means_everything_granted() {
        // 앱이 스코프를 적지 않는 것은 "네가 준 것 전부"라는 뜻이다 — 빈 문자열로 해석하면
        // 로그인은 되지만 아무것도 못 하는 토큰이 나온다.
        assert_eq!(grant_scopes("chat:read chat:write", ""), "chat:read chat:write");
        assert_eq!(grant_scopes("chat:read chat:write", "   "), "chat:read chat:write");
        assert_eq!(grant_scopes("", ""), "");
    }
}
