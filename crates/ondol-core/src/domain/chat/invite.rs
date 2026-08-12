//! 초대 링크 · 공개 채널 (§11-5, D-201) — 아직 안에 없는 사람을 들이는 규칙.
//!
//! 응용 포트는 `application/chat_invites.rs`. **거부 방식이 경로마다 다르다** — 링크는
//! 만료·폐기·상한·차단을 한 코드로 답하고(숨길 것이 있다), 채널 참여는 차단을 차단이라 말한다.

use super::*;

/// 초대 링크 기본 유효기간(일) — 앱 `rules.ts::INVITE_DEFAULT_TTL_DAYS` 와 같은 값.
pub const INVITE_DEFAULT_TTL_DAYS: i64 = 7;
/// 유효기간 상한(일). 상한이 없으면 "100년"으로 사실상 무기한 링크가 만들어져,
/// `expires_at NOT NULL` 이 지키려던 것이 무의미해진다.
pub const INVITE_MAX_TTL_DAYS: i64 = 90;

/// 링크 코드 바이트 수 — base64url 로 22자가 된다. 128bit 은 추측이 불가능한 범위다.
pub const INVITE_CODE_BYTES: usize = 16;

/// 요청받은 유효기간을 허용 범위로 (순수). 0 이하는 기본값으로 본다.
pub fn clamp_invite_ttl(requested_days: Option<i64>) -> i64 {
    match requested_days {
        Some(d) if d > 0 => d.min(INVITE_MAX_TTL_DAYS),
        _ => INVITE_DEFAULT_TTL_DAYS,
    }
}

/// 링크 판정에 필요한 사실들 — 앱 `rules.ts::InviteState` 의 짝.
#[derive(Debug, Clone, Copy)]
pub struct InviteState {
    pub expires_at: i64,
    pub max_uses: Option<i32>,
    pub used_count: i32,
    pub revoked_at: Option<i64>,
}

/// 이 링크를 지금 쓸 수 있는가 (순수) — 앱 `rules.ts::inviteUsable` 의 짝.
///
/// 만료는 **경계에서 이미 닫혀 있다**(`<=`): 만료 시각을 "아직 유효한 마지막 순간"으로 두면
/// 화면이 "만료됨"을 그리는 동안에도 서버는 받아 준다.
pub fn invite_usable(inv: &InviteState, now: i64) -> bool {
    if inv.revoked_at.is_some() {
        return false;
    }
    if inv.expires_at <= now {
        return false;
    }
    match inv.max_uses {
        Some(max) => inv.used_count < max,
        None => true,
    }
}

/// 링크로 들어갈 수 있는가 (순수) — 앱 `rules.ts::canAcceptInvite` 의 짝.
///
/// **차단이 링크보다 세다** (§11-3 우선). 방장이 차단한 사람은 링크를 손에 넣어도 못 들어온다 —
/// 그러지 않으면 차단당한 사람이 링크 하나로 차단을 무효화한다.
///
/// 서버의 **수락 경로는 이 함수를 쓰지 않는다**: 만료·폐기·상한의 판정은 어댑터의 한 문장이
/// 원자적으로 내리고(중복해 두면 앞의 검사가 시험되지 않은 채 남는다), 차단만 응용이 본다.
/// 여기는 **미리보기와 앱 화면의 명세**다 — 세 사유의 규칙이 어디에 있는지를 이 한 곳이 말한다.
pub fn can_accept_invite(
    inv: &InviteState,
    now: i64,
    blocked_by_owner: bool,
) -> Result<(), ChatError> {
    if blocked_by_owner {
        // **거부 사유를 나누지 않는다**: "차단당했습니다"를 돌려주면 링크를 주운 사람이
        // 자기가 그 방장에게 차단됐다는 사실을 알게 된다.
        return Err(ChatError::InviteUnusable);
    }
    if !invite_usable(inv, now) {
        return Err(ChatError::InviteUnusable);
    }
    Ok(())
}

/// 스스로 들어갈 수 있는 대화인가 (순수) — 디렉터리에서 누른 "참여".
///
/// 링크 없이 들어가는 유일한 경로라 조건이 가장 좁다: **공개된 채널만**.
/// 공개 여부만 보고 종류를 보지 않으면, 실수로 공개된 그룹에 아무나 들어온다.
pub fn authorize_join(
    kind: Kind,
    visibility: Visibility,
    blocked_by_owner: bool,
) -> Result<(), ChatError> {
    if kind != Kind::Channel || visibility != Visibility::Public {
        return Err(ChatError::NotJoinable);
    }
    if blocked_by_owner {
        return Err(ChatError::BlockedFromConversation);
    }
    Ok(())
}

/// 초대 링크를 만들거나 폐기할 수 있는가 (순수).
///
/// 방장만. 멤버가 링크를 만들 수 있으면 방장이 모르는 사이에 사람이 들어오고,
/// 그건 방장에게 초대 권한을 준 것과 같은 일이 된다.
pub fn can_manage_invites(kind: Kind, my_role: Role) -> bool {
    match kind {
        // 1:1 에 초대 링크를 두면 참여자 2명이라는 전제가 링크 한 번에 깨진다.
        Kind::Direct => false,
        Kind::Group | Kind::Channel => my_role == Role::Owner,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000;

    fn invite() -> InviteState {
        InviteState {
            expires_at: NOW + 86_400,
            max_uses: None,
            used_count: 0,
            revoked_at: None,
        }
    }

    #[test]
    fn an_invite_is_usable_until_it_expires_is_revoked_or_runs_out() {
        assert!(invite_usable(&invite(), NOW));
        assert!(!invite_usable(&InviteState { revoked_at: Some(NOW - 1), ..invite() }, NOW));
        assert!(!invite_usable(&InviteState { max_uses: Some(3), used_count: 3, ..invite() }, NOW));
        assert!(invite_usable(&InviteState { max_uses: Some(3), used_count: 2, ..invite() }, NOW));
    }

    #[test]
    fn an_invite_is_already_closed_at_its_expiry_instant() {
        let inv = InviteState { expires_at: NOW, ..invite() };
        assert!(!invite_usable(&inv, NOW));
        assert!(invite_usable(&inv, NOW - 1));
    }

    #[test]
    fn a_block_beats_a_working_invite_link() {
        assert!(can_accept_invite(&invite(), NOW, false).is_ok());
        assert_eq!(
            can_accept_invite(&invite(), NOW, true).unwrap_err(),
            ChatError::InviteUnusable
        );
    }

    #[test]
    fn a_blocked_user_and_a_dead_link_get_the_same_answer() {
        let dead = InviteState { revoked_at: Some(NOW - 1), ..invite() };
        assert_eq!(
            can_accept_invite(&dead, NOW, false).unwrap_err(),
            can_accept_invite(&invite(), NOW, true).unwrap_err()
        );
    }

    #[test]
    fn invite_ttl_is_clamped_and_defaults() {
        assert_eq!(clamp_invite_ttl(None), INVITE_DEFAULT_TTL_DAYS);
        assert_eq!(clamp_invite_ttl(Some(0)), INVITE_DEFAULT_TTL_DAYS);
        assert_eq!(clamp_invite_ttl(Some(-3)), INVITE_DEFAULT_TTL_DAYS);
        assert_eq!(clamp_invite_ttl(Some(3)), 3);
        // 상한이 없으면 "36500일"로 사실상 무기한 링크가 만들어져,
        // `expires_at NOT NULL` 이 지키려던 것이 무의미해진다.
        assert_eq!(clamp_invite_ttl(Some(36_500)), INVITE_MAX_TTL_DAYS);
    }

    #[test]
    fn joining_requires_both_a_channel_and_public_visibility() {
        assert!(authorize_join(Kind::Channel, Visibility::Public, false).is_ok());
        for (k, v) in [
            (Kind::Channel, Visibility::Private),
            (Kind::Group, Visibility::Public),
            (Kind::Direct, Visibility::Public),
        ] {
            assert_eq!(
                authorize_join(k, v, false).unwrap_err(),
                ChatError::NotJoinable,
                "{k:?}/{v:?}"
            );
        }
    }

    #[test]
    fn a_blocked_user_cannot_join_a_public_channel() {
        assert_eq!(
            authorize_join(Kind::Channel, Visibility::Public, true).unwrap_err(),
            ChatError::BlockedFromConversation
        );
    }

    #[test]
    fn only_the_owner_manages_invite_links_and_never_in_a_direct() {
        assert!(can_manage_invites(Kind::Group, Role::Owner));
        assert!(can_manage_invites(Kind::Channel, Role::Owner));
        assert!(!can_manage_invites(Kind::Group, Role::Member));
        // 1:1 에 링크를 두면 참여자 2명이라는 전제가 링크 한 번에 깨진다.
        assert!(!can_manage_invites(Kind::Direct, Role::Owner));
    }
}
