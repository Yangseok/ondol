//! 관리자 감사 로그 (D-138) — 권한·금전 조작의 행위자 추적.
//!
//! 권한 경계 수선(D-138 5~9)이 **승격 경로를 막는 층**이라면, 이 모듈은 **사고 후 원인을
//! 규명하는 층**이다. 둘은 대체 관계가 아니다 — 막았어도 누가 무엇을 했는지는 남아야 한다.
//!
//! 기록은 **best-effort**다. 감사 기록 실패가 본 작업(권한 회수·환불 등)을 막으면 운영이
//! 마비되므로 오류를 전파하지 않는다. 다만 **조용히 삼키지는 않는다**(D-101/D-102 정신) —
//! 실패는 `tracing::error!`로 남겨 관측 가능하게 한다.

use crate::auth::CurrentUser;
use crate::AppState;

/// 감사 대상 조작 — 문자열 오타를 막기 위해 열거로 고정한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditAction {
    /// 관리자 권한 부여 (= 슈퍼관리자 승격)
    AdminGrant,
    /// 관리자 권한 회수
    AdminRevoke,
    /// 회원 강제 삭제
    MemberDelete,
    /// 계정 병합 (D-088)
    MemberMerge,
    /// 포인트 수동 증감
    PointAdjust,
    /// 그룹의 관리 권한 변경
    RoleCapsChange,
    /// 채팅 신고 처리 — 스냅샷 열람 대상이라 누가 언제 봤는지가 남아야 한다 (§16-2).
    ChatReportResolve,
    /// 채팅 대화 전체 열람 (D-213, D-198 번복) — 되돌린 프라이버시 경계라 누가 언제
    /// 어느 대화를 봤는지가 남아야 한다.
    ChatConversationView,
    /// SNS 채널 자격증명 조작 (D-253) — 등록/삭제/연결테스트. 토큰을 쥔 조작이라
    /// 권한 부여와 같은 급으로 본다. 발행 자체는 `social_posts.author_id` 로 충분하다.
    SocialAccountChange,
    /// 관리자가 회원 이메일을 바꿈 (D-306) — 이메일은 외부 앱(OIDC)에 신원으로 나가므로,
    /// 확인 링크 없이 바뀌는 유일한 경로를 누가 썼는지 남긴다.
    MemberEmailChange,
}

impl AuditAction {
    pub fn as_str(self) -> &'static str {
        match self {
            AuditAction::AdminGrant => "admin_grant",
            AuditAction::AdminRevoke => "admin_revoke",
            AuditAction::MemberDelete => "member_delete",
            AuditAction::MemberMerge => "member_merge",
            AuditAction::PointAdjust => "point_adjust",
            AuditAction::RoleCapsChange => "role_caps_change",
            AuditAction::ChatReportResolve => "chat_report_resolve",
            AuditAction::ChatConversationView => "chat_conversation_view",
            AuditAction::SocialAccountChange => "social_account_change",
            AuditAction::MemberEmailChange => "member_email_change",
        }
    }
}

/// 감사 기록 한 건. 대상이 없는 조작도 있으므로 target 은 전부 선택적이다.
pub struct AuditEntry<'a> {
    pub action: AuditAction,
    pub target_kind: &'a str,
    pub target_id: Option<i64>,
    pub target_name: &'a str,
    pub detail: &'a str,
    pub ip: &'a str,
}

/// 감사 로그를 남긴다 (best-effort).
///
/// 호출부는 **조작이 실제로 일어난 뒤**에 부른다 — 시도만 하고 실패한 것은 감사 대상이 아니다
/// (거부는 이미 `tracing::warn!`으로 남는다).
pub async fn record(state: &AppState, actor: &CurrentUser, entry: AuditEntry<'_>) {
    let result = sqlx::query(
        "INSERT INTO admin_audit_log
         (actor_id, actor_name, action, target_kind, target_id, target_name, detail, ip)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(actor.id)
    .bind(&actor.nickname)
    .bind(entry.action.as_str())
    .bind(entry.target_kind)
    .bind(entry.target_id)
    .bind(entry.target_name)
    .bind(entry.detail)
    .bind(entry.ip)
    .execute(&state.pool)
    .await;
    if let Err(e) = result {
        // 본 작업은 이미 끝났다 — 여기서 오류를 전파하면 성공한 조작이 실패로 보인다.
        // 대신 반드시 관측 가능하게 남긴다(삼키지 않음).
        tracing::error!(
            actor = actor.id,
            action = entry.action.as_str(),
            target = entry.target_id,
            "감사 로그 기록 실패: {e}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_keys_are_stable() {
        // DB 에 저장되는 키라 바뀌면 과거 기록의 의미가 달라진다 — 값 자체를 못박는다.
        assert_eq!(AuditAction::AdminGrant.as_str(), "admin_grant");
        assert_eq!(AuditAction::AdminRevoke.as_str(), "admin_revoke");
        assert_eq!(AuditAction::MemberDelete.as_str(), "member_delete");
        assert_eq!(AuditAction::MemberMerge.as_str(), "member_merge");
        assert_eq!(AuditAction::PointAdjust.as_str(), "point_adjust");
        assert_eq!(AuditAction::RoleCapsChange.as_str(), "role_caps_change");
        assert_eq!(AuditAction::ChatReportResolve.as_str(), "chat_report_resolve");
        assert_eq!(AuditAction::ChatConversationView.as_str(), "chat_conversation_view");
    }

    #[test]
    fn action_keys_are_unique() {
        let keys = [
            AuditAction::AdminGrant,
            AuditAction::AdminRevoke,
            AuditAction::MemberDelete,
            AuditAction::MemberMerge,
            AuditAction::PointAdjust,
            AuditAction::RoleCapsChange,
            AuditAction::ChatReportResolve,
            AuditAction::ChatConversationView,
        ]
        .map(|a| a.as_str());
        let mut sorted = keys.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), keys.len(), "감사 키가 중복되면 조회가 뒤섞인다");
    }
}
