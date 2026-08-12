//! 푸시 발송 (§5-E, D-137/D-208) — 누구에게 보내고, 어떤 실패에서 토큰을 지우는가.
//!
//! `chat_push.rs` 워커가 읽는 정본. 발송 판정은 **메시지가 아니라 그 순간의 상태**를 본다.

use super::*;

/// 이 참여자에게 푸시를 보낼지 (순수) — **안읽음이면서 음소거가 아닐 때만**.
///
/// 두 판정을 하나로 묶는 이유: 워커가 각각 따로 부르면 한쪽만 적용하는 실수가 나기 쉽다
/// (예: 뮤트만 걸러내고 이미 읽은 사람에게도 보낸다). `is_unread`가 발신자 본인도 걸러낸다.
pub fn should_push(
    last_read: Option<i64>,
    msg_id: i64,
    sender_id: Option<i64>,
    me: i64,
    settings: &MySettings,
    now_unix: i64,
) -> bool {
    is_unread(last_read, msg_id, sender_id, me) && !is_muted(settings, now_unix)
}

/// Expo 푸시 티켓 오류로 토큰을 지울지 (순수) — `DeviceNotRegistered`만 지운다.
///
/// 다른 오류(`MessageTooBig`·`MessageRateExceeded` 등)는 토큰이 아니라 그 요청 자체의
/// 문제라, 지우면 다음 정상 메시지도 그 기기에 못 간다.
pub fn should_forget_push_token(expo_error_code: &str) -> bool {
    expo_error_code == "DeviceNotRegistered"
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000;

    fn settings() -> MySettings {
        MySettings::default()
    }

    #[test]
    fn pushes_only_the_unread_and_unmuted() {
        let s = settings();
        // 안읽음 + 알림 켬 → 보낸다.
        assert!(should_push(Some(5), 6, Some(1), 2, &s, NOW));
        // 이미 읽었다(last_read >= msg_id) → 안 보낸다.
        assert!(!should_push(Some(6), 6, Some(1), 2, &s, NOW));
        // 발신자 본인 → 안 보낸다(is_unread가 걸러낸다).
        assert!(!should_push(Some(5), 6, Some(2), 2, &s, NOW));
    }

    #[test]
    fn muted_participant_gets_no_push_even_if_unread() {
        let s = MySettings { muted_until: Some(NOW + 3_600), ..settings() };
        assert!(!should_push(Some(5), 6, Some(1), 2, &s, NOW));
    }

    #[test]
    fn expired_mute_does_not_block_a_push() {
        let s = MySettings { muted_until: Some(NOW - 1), ..settings() };
        assert!(should_push(Some(5), 6, Some(1), 2, &s, NOW));
    }

    #[test]
    fn device_not_registered_forgets_the_token() {
        assert!(should_forget_push_token("DeviceNotRegistered"));
    }

    #[test]
    fn other_expo_errors_keep_the_token() {
        // 이 오류들은 토큰이 아니라 요청 쪽 문제다 — 지우면 다음 정상 메시지도 못 받는다.
        assert!(!should_forget_push_token("MessageTooBig"));
        assert!(!should_forget_push_token("MessageRateExceeded"));
        assert!(!should_forget_push_token("InvalidCredentials"));
        assert!(!should_forget_push_token(""));
    }
}
