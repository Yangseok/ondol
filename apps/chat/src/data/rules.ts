/**
 * 서버 도메인 규칙의 **거울** (§11-0 드리프트 방어 3 · D-171).
 *
 * 목업이 화면에 답을 주는 동안, 그 답은 서버가 줄 답과 같아야 한다. 다르면 화면은 조용히
 * "서버에 없는 동작"에 기대게 되고, 연결하는 날 붙이는 게 아니라 다시 쓰게 된다.
 * 그래서 판정을 목업 안에 흩어 두지 않고 **여기 한 곳에 순수 함수로** 모은다 —
 * 목업도 이걸 부르고, 화면도 이걸 부른다(버튼 비활성 여부 같은 선판정).
 *
 * ## 서버와의 대조 규약
 *
 * 각 함수에 `@server` 로 짝을 적는다(M8 의 `crates/ondol-core/src/domain/chat.rs`).
 * 이름을 snake_case 로 맞추지 않고 camelCase + 주석으로 두는 이유는 TS 관용을 지키기 위해서다 —
 * 대조는 `@server` 를 grep 하면 그대로 끝난다. **M8 은 이 파일을 먼저 읽고 구현한다.**
 *
 * ## 이 파일에 없는 것
 *
 * 서버만 알 수 있는 것(레이트리밋 실제 카운터, 캡차 판정, 토큰 발급)은 여기 없다.
 * 상한값처럼 **화면이 미리 알아야 하는 숫자**만 상수로 둔다.
 */
import type {
  Conversation,
  Friend,
  HistoryVisibility,
  Message,
  ReportReason,
  Role,
} from '../api/types';

// ── 상수 (서버와 같은 값이어야 한다) ──────────────────────────────────────────

/** 메시지 본문 상한 (§11-4 2-1 — CHECK length BETWEEN 0 AND 4000) */
export const MAX_MESSAGE_LENGTH = 4000;

/** 친구 수 상한 (§11-2) — 무제한이면 목록 화면과 스팸 방어가 동시에 무너진다 */
export const MAX_FRIENDS = 2000;

/**
 * 참여자 상한의 상한 (D-169) — 방장이 정원(§16-3-A)을 아무리 크게 불러도 이걸 넘지 못한다.
 * @server domain::chat::MAX_PARTICIPANTS
 */
export const MAX_PARTICIPANTS = 100;

/**
 * 방의 유효 정원 — 방장이 정한 값(`customCap`)과 전역 상한 중 더 작은 쪽.
 * `customCap` 이 없거나 0 이하면 전역 상한을 그대로 쓴다.
 * @server domain::chat::effective_capacity
 */
export function effectiveCapacity(customCap: number | null | undefined): number {
  if (customCap != null && customCap > 0) return Math.min(customCap, MAX_PARTICIPANTS);
  return MAX_PARTICIPANTS;
}

/** 거절당한 뒤 다시 요청하기까지 (§11-2) */
export const FRIEND_REREQUEST_DAYS = 7;

/** 초대 링크 기본 유효기간 (§11-5) — 만료는 선택이 아니라 필수다 */
export const INVITE_DEFAULT_TTL_DAYS = 7;

/** 신고 사유 — 서버 CHECK 제약과 같은 집합·같은 순서(화면 정렬이 서버와 어긋나지 않게) */
export const REPORT_REASONS: ReportReason[] = ['spam', 'abuse', 'sexual', 'illegal', 'other'];

/** 신고 스냅샷에 담기는 앞뒤 메시지 수 (§11-3) — 화면의 "이 대화가 함께 전달됩니다" 안내에 쓴다 */
export const REPORT_SNAPSHOT_CONTEXT = 5;

/**
 * 전송 레이트리밋 창 (§11-4 2-4). 화면은 이 값으로 **미리** 막아 서버 429 를 덜 만든다 —
 * 그래도 서버가 최종 판정이다(클라 상한은 UX, 서버 상한은 방어).
 */
export const RATE_LIMITS = {
  /** 10초에 20건 */
  messagesPerBurst: { limit: 20, windowSeconds: 10 },
  /** 1분에 60건 */
  messagesPerMinute: { limit: 60, windowSeconds: 60 },
} as const;

// ── 친구 (§11-2) ──────────────────────────────────────────────────────────────

/**
 * 친구 요청을 보냈을 때 무슨 일이 일어나는가.
 *
 * `already_friends` 와 `accepted` 를 나누는 이유: 둘 다 성공이지만 화면 문구가 다르다
 * (교차 요청으로 **방금** 친구가 된 것과, 원래 친구였던 것).
 *
 * @server domain::chat::friend_request_outcome
 */
export type FriendRequestOutcome =
  | 'requested'
  /** 상대가 이미 나에게 요청해 둔 상태 → 새 행을 만들지 않고 그 행이 성립한다 */
  | 'accepted'
  | 'already_friends'
  | 'self'
  | 'blocked'
  | 'limit_reached'
  /** 거절당한 뒤 유예 기간이 안 지났다 */
  | 'rejected_recently';

/**
 * 연속 거절이 이 값 미만이면 유예(`FRIEND_REREQUEST_DAYS`)를 아예 안 본다 (D-226) —
 * 실수로 한두 번 거절했을 수도 있는데 곧장 막으면 사용자는 자기가 뭘 잘못했는지도 모른
 * 채 갇힌다. "패턴"(연속 3번)이 보일 때만 진짜로 막는다.
 * @server domain::chat::FRIEND_REJECT_STRIKES
 */
export const FRIEND_REJECT_STRIKES = 3;

export interface FriendRequestContext {
  meId: number;
  targetId: number;
  /**
   * 나와 상대 사이에 이미 있는 관계(없으면 null). `reject_streak` 은 API 응답(`Friend`)엔
   * 없다 — 실제 판정은 서버가 하므로 굳이 안 흘린다(D-165 전용 DTO 원칙과 같은 이유).
   * 이 판정 함수는 **목업 전용**이라 목업이 자기 저장소에서 채워 넣는다.
   */
  existing: (Friend & { reject_streak: number }) | null;
  /** 어느 방향이든 차단이 있으면 true — 차단은 친구보다 세다 */
  blocked: boolean;
  myFriendCount: number;
  now: Date;
}

/**
 * @server domain::chat::friend_request_outcome
 *
 * 순서가 규칙이다: 자기 자신 → 차단 → 기존 관계 → 상한.
 * 차단을 상한보다 뒤에 두면 "친구가 꽉 찼습니다"가 차단 사실을 흘린다.
 */
export function friendRequestOutcome(ctx: FriendRequestContext): FriendRequestOutcome {
  if (ctx.meId === ctx.targetId) return 'self';
  if (ctx.blocked) return 'blocked';

  const existing = ctx.existing;
  if (existing) {
    if (existing.status === 'accepted') return 'already_friends';
    if (existing.status === 'pending') {
      // 교차 요청은 즉시 성립한다 — 아니면 서로 요청해 놓고 둘 다 상대의 수락을 기다린다.
      return existing.outgoing ? 'requested' : 'accepted';
    }
    // 거절은 행을 남긴다(지우면 즉시 재요청이 가능해 거절이 무의미해진다).
    // 단 **거절한 쪽이 먼저 요청하면 즉시 성립**한다 — 마음이 바뀐 경우다.
    if (existing.status === 'rejected') {
      if (!existing.outgoing) return 'requested'; // 내가 거절했던 상대에게 내가 요청
      if (existing.reject_streak >= FRIEND_REJECT_STRIKES && !rejectionCooledDown(existing, ctx.now)) {
        return 'rejected_recently';
      }
    }
  }

  if (ctx.myFriendCount >= MAX_FRIENDS) return 'limit_reached';
  return 'requested';
}

/** @server domain::chat::rejection_cooled_down */
export function rejectionCooledDown(rel: Friend, now: Date): boolean {
  if (!rel.responded_at) return true;
  const elapsedDays = (now.getTime() - new Date(rel.responded_at).getTime()) / 86_400_000;
  return elapsedDays >= FRIEND_REREQUEST_DAYS;
}

// ── 차단 (§11-3) ──────────────────────────────────────────────────────────────

/**
 * 차단 상대의 메시지는 **지우지 않고 접는다** — 그룹에서는 "차단한 사용자의 메시지"로 접히고
 * 펼칠 수 있다. 지워 버리면 대화 맥락에 구멍이 생겨 남은 사람들의 대화가 읽히지 않는다.
 *
 * @server domain::chat::is_hidden_by_block
 */
export function isHiddenByBlock(message: Message, blockedIds: readonly number[]): boolean {
  return message.sender_id != null && blockedIds.includes(message.sender_id);
}

/**
 * 차단 상대와 direct 대화를 열 수 있는가 (409 blocked).
 *
 * **이미 같은 그룹에 있는 것은 막지 않는다** — 그룹 소속은 방장의 몫이고, 나는 메시지만 안 보면 된다.
 *
 * @server domain::chat::can_open_direct
 */
export function canOpenDirect(targetId: number, blockedIds: readonly number[]): boolean {
  return !blockedIds.includes(targetId);
}

// ── 메시지 (§11-4) ────────────────────────────────────────────────────────────

/**
 * 보낼 수 있는 메시지인가 (2-1).
 * 본문 CHECK 이 0 자를 허용하도록 완화되므로, "본문·첨부 둘 다 빈 메시지 금지"는 **도메인 규칙**이다.
 *
 * @server domain::chat::is_sendable
 */
export function isSendable(content: string, attachmentCount: number): boolean {
  const trimmed = content.trim();
  if (trimmed.length > MAX_MESSAGE_LENGTH) return false;
  return trimmed.length > 0 || attachmentCount > 0;
}

/**
 * 오프라인 전송 큐(§11-4 2-8)의 멱등키 — 보내기 전에 만들어 두면, 네트워크 실패로
 * 재시도해도 **같은 값**을 다시 실어 보낼 수 있다. 서버가 `UNIQUE(conversation_id,
 * client_message_id)`로 중복을 걸러 기존 메시지를 그대로 돌려주므로(D-148 선점), 실제로
 * 도착했는데 응답만 유실된 경우에도 메시지가 두 번 남지 않는다.
 *
 * CSPRNG 가 아니다 — `generateRoomSlug()` 와 같은 판단이다: 이 값은 비밀이 아니라 "같은
 * 전송인지"만 구분하면 충분하고, 충돌 확률은 이미 무시할 수준이다(v4 UUID ≈ 2^122).
 *
 * @server (화면 전용 — 서버는 값을 받기만 한다, `uuid::Uuid`가 형식만 본다)
 */
export function generateClientMessageId(): string {
  const hex = () => Math.floor(Math.random() * 16).toString(16);
  const bytes = Array.from({ length: 32 }, hex);
  bytes[12] = '4'; // 버전 4
  bytes[16] = ((Math.floor(Math.random() * 4) + 8)).toString(16); // 변형 비트(8~b)
  const s = bytes.join('');
  return `${s.slice(0, 8)}-${s.slice(8, 12)}-${s.slice(12, 16)}-${s.slice(16, 20)}-${s.slice(20)}`;
}

/**
 * 이 대화에 쓸 수 있는가 (§11-5 read_only → 403 read_only_conversation).
 *
 * @server domain::chat::can_send_in
 */
export function canSendIn(conversation: Pick<Conversation, 'read_only'>, myRole: Role): boolean {
  return !conversation.read_only || myRole === 'owner';
}

/**
 * 메시지를 지울 수 있는가 (2-2) — 본인 또는 그룹 방장.
 * 이미 지워진 메시지는 다시 지우지 않는다(멱등이 아니라 **무의미**하다 — 화면에서 버튼을 감춘다).
 *
 * @server domain::chat::can_delete_message
 */
export function canDeleteMessage(message: Message, meId: number, myRole: Role): boolean {
  if (message.deleted_at) return false;
  return message.sender_id === meId || myRole === 'owner';
}

/**
 * 신고할 수 있는 메시지인가 (§11-3).
 * **삭제된 메시지도 신고할 수 있다** — 신고 스냅샷은 원본과 독립이고, 지우고 도망가는 것을 막는 것이
 * 스냅샷의 목적이다. 다만 내 메시지는 신고 대상이 아니다.
 *
 * @server domain::chat::can_report_message
 */
export function canReportMessage(message: Message, meId: number): boolean {
  return message.sender_id != null && message.sender_id !== meId;
}

// ── 열람 범위 (§11-4 2-11) ────────────────────────────────────────────────────

/**
 * 이 메시지가 나에게 보이는가 — `since_join` 이면 내가 들어온 뒤의 것만.
 *
 * 판정 기준은 `chat_participants.joined_at` 이다. 공개 채널이 기본 `since_join` 인 이유:
 * 누구나 들어올 수 있는 곳에서 가입 전 대화가 전부 열리면, 참여가 곧 열람권이 된다.
 *
 * @server domain::chat::is_within_history
 */
export function isWithinHistory(
  message: Pick<Message, 'created_at'>,
  historyVisibility: HistoryVisibility,
  myJoinedAt: string,
): boolean {
  if (historyVisibility === 'all') return true;
  return new Date(message.created_at).getTime() >= new Date(myJoinedAt).getTime();
}

// ── 보존 (§11-6) ──────────────────────────────────────────────────────────────

/**
 * 실제로 적용되는 보존 일수. `0`은 무제한(뼈대 기본은 아무것도 지우지 않는다).
 *
 * 전역 정책 하나뿐이다 — 대화별(방장) 축은 D-227에서 없앴다: 운영자가 정한 값을 개별
 * 대화가 뚫을 수 있게 미리 대비하는 것은 이 뼈대에 과한 설계였다.
 */
export function effectiveRetentionDays(globalDays: number): number {
  return globalDays > 0 ? globalDays : 0;
}

/**
 * 보존 기간이 켜지면 상단에 **항상** 안내를 띄운다 —
 * 지워지는데 알리지 않으면 사용자는 그것을 사고로 여긴다 (D-157).
 *
 * @server (화면 전용 — 서버 짝 없음)
 */
export function shouldShowRetentionNotice(globalDays: number): boolean {
  return effectiveRetentionDays(globalDays) > 0;
}

// ── 초대 링크 (§11-5) ─────────────────────────────────────────────────────────

export interface InviteState {
  expires_at: string;
  max_uses: number | null;
  used_count: number;
  revoked_at: string | null;
}

/**
 * 이 링크를 지금 쓸 수 있는가.
 *
 * @server domain::chat::invite_usable
 */
export function inviteUsable(invite: InviteState, now: Date): boolean {
  if (invite.revoked_at) return false;
  if (new Date(invite.expires_at).getTime() <= now.getTime()) return false;
  if (invite.max_uses != null && invite.used_count >= invite.max_uses) return false;
  return true;
}

/**
 * 링크로 대화에 들어갈 수 있는가 — **차단이 링크보다 세다** (§11-3 우선).
 *
 * 서버의 수락 경로는 이 규칙을 **한 조각으로 쓰지 않는다**: 차단만 응용 층이 보고,
 * 만료·폐기·상한은 어댑터의 한 문장(`UPDATE ... WHERE used_count < max_uses`)이
 * 원자적으로 판정한다. 여기는 화면이 버튼을 미리 흐리게 하기 위한 짝이므로,
 * **최종 판정은 언제나 서버 응답**이다(410 `invite_unusable`).
 *
 * @server domain::chat::can_accept_invite (명세) · consume_and_join (실제 판정)
 */
export function canAcceptInvite(
  invite: InviteState,
  now: Date,
  blockedByOwner: boolean,
): boolean {
  return !blockedByOwner && inviteUsable(invite, now);
}

// ── 참여자 상한 ───────────────────────────────────────────────────────────────

/**
 * 참여자를 더 받을 수 있는가.
 * 예전엔 공개 채널에 상한을 아예 안 걸었다(§11-5 최초 결정) — 이제 방장이 채널 정원을
 * 직접 정할 수 있게 되면서(§16-3-A) 채널도 같은 공식을 탄다. 정원을 안 정하면 지금까지와
 * 동일하게 전역 상한(100명)이 상한이다.
 *
 * @server domain::chat::can_admit_participant
 */
export function canAdmitParticipant(
  kind: Conversation['kind'],
  currentCount: number,
  customCap?: number | null,
): boolean {
  if (kind === 'direct') return false; // 1:1 은 참여자를 바꿀 수 없다
  return currentCount < effectiveCapacity(customCap);
}

/**
 * 방 만들기 화면이 쓸 임의 주소 — 사용자가 직접 고르지 않는다(§16-3-A 스펙: 폼은 이름 +
 * 정원 + 공개/비밀번호뿐, 주소는 안 받는다). 사람이 아니라 URL이 읽을 값이라 충돌
 * 확률만 낮으면 충분하다(영숫자 10자 ≈ 36^10 조합).
 *
 * @server (화면 전용 — 서버는 값을 받기만 한다, domain::chat::normalize_slug 가 형식만 본다)
 */
export function generateRoomSlug(): string {
  const chars = 'abcdefghijklmnopqrstuvwxyz0123456789';
  let s = '';
  for (let i = 0; i < 10; i++) s += chars[Math.floor(Math.random() * chars.length)];
  return `room-${s}`;
}

// ── 대화별 설정 (§11-4 2-6) ───────────────────────────────────────────────────

/**
 * 지금 알림이 꺼져 있는가.
 *
 * `muted_until` 은 **시각**이지 불리언이 아니다 — "1시간만 끄기"처럼 기간을 고를 수 있어야
 * 하고, 그러려면 켜고 끄는 두 상태로는 표현되지 않는다. 지난 시각은 자동으로 풀린다.
 *
 * @server domain::chat::is_muted
 */
export function isMuted(settings: { muted_until: string | null }, now: Date): boolean {
  if (!settings.muted_until) return false;
  return new Date(settings.muted_until).getTime() > now.getTime();
}

/**
 * 목록에서 감출 대화인가.
 *
 * **숨김은 나가기와 다르다**: 대화에서 빠지는 것이 아니라 목록에서 잠시 치우는 것이고,
 * **새 메시지가 오면 돌아온다.** 그래서 판정은 "숨겼는가"가 아니라
 * "숨긴 뒤로 새 메시지가 없었는가"다 — 서버도 새 메시지가 오면 `hidden_at` 을 비운다.
 *
 * @server domain::chat::is_hidden_from_list
 */
export function isHiddenFromList(
  settings: { hidden_at: string | null },
  lastMessageAt: string | null,
): boolean {
  if (!settings.hidden_at) return false;
  if (!lastMessageAt) return true;
  return new Date(lastMessageAt).getTime() <= new Date(settings.hidden_at).getTime();
}

/**
 * 목록 정렬 — **고정이 먼저, 그다음 최근 활동순**.
 *
 * 고정끼리는 **나중에 고정한 것이 위**다(가장 최근 의도를 존중한다).
 *
 * @server (목록 정렬은 서버 쿼리가 같은 순서로 준다)
 */
export function sortConversations<
  T extends { updated_at: string; my_settings: { pinned_at: string | null } },
>(cards: readonly T[]): T[] {
  return [...cards].sort((a, b) => {
    const pa = a.my_settings.pinned_at;
    const pb = b.my_settings.pinned_at;
    if (pa && !pb) return -1;
    if (!pa && pb) return 1;
    if (pa && pb) return pb.localeCompare(pa);
    return b.updated_at.localeCompare(a.updated_at);
  });
}

/** 알림을 끌 수 있는 기간 선택지(시간). `null` = 무기한 */
export const MUTE_DURATIONS: (number | null)[] = [1, 8, 24 * 7, null];

/**
 * 딥링크 × 인증 게이트 (§11-7 M9 잔여, D-216) — 비로그인 상태에서 딥링크(초대·푸시 등)로
 * 들어오면 인증 게이트가 로그인 화면으로 튕긴다. 그 자체는 맞지만, 로그인이 끝난 뒤 원래
 * 가려던 곳을 잊고 기본 화면(대화 목록)으로 보내면 **딥링크가 가리킨 맥락이 사라진다**.
 * 초대만의 문제가 아니다 — 어떤 딥링크든 같은 구멍을 공유한다.
 *
 * `app/_layout.tsx::useAuthGate`가 튕기기 직전 `usePathname()`을 세션 스토어의
 * `pendingRedirect`(비영속 — 앱을 다시 켰을 때 낡은 목적지로 돌아가면 안 된다)에 저장해 뒀다가,
 * 로그인 성공 시 `destinationAfterLogin`으로 복귀 경로를 계산한다.
 */
export function shouldRememberDestination(pathname: string, inAuthGroup: boolean): boolean {
  return !inAuthGroup && pathname.length > 0;
}

/** 기억해 둔 목적지가 있으면 그리로, 없으면(맨 처음 실행 등) 대화 목록으로 — 기존 기본값. */
export function destinationAfterLogin(pendingRedirect: string | null): string {
  return pendingRedirect && pendingRedirect.length > 0 ? pendingRedirect : '/(tabs)';
}
