/**
 * 규칙 거울의 단위 테스트 (§11-0 드리프트 방어 3 · D-183).
 *
 * 여기서 고정하는 것은 **판정**이지 구현이 아니다. M8 에서 서버 `domain/chat.rs` 를 TDD 로 쓸 때
 * 같은 표를 그대로 옮겨 쓸 수 있도록, 각 케이스에 규칙의 **이유**를 적어 둔다 —
 * 두 구현이 갈라지면 어느 쪽이 틀렸는지 이 문장이 답한다.
 */
import { describe, expect, it } from 'vitest';

import type { Friend, Message, UserSummary } from '../api/types';
import {
  FRIEND_REJECT_STRIKES,
  FRIEND_REREQUEST_DAYS,
  MAX_FRIENDS,
  MAX_MESSAGE_LENGTH,
  canAcceptInvite,
  canAdmitParticipant,
  effectiveCapacity,
  generateRoomSlug,
  canDeleteMessage,
  canOpenDirect,
  canReportMessage,
  canSendIn,
  destinationAfterLogin,
  effectiveRetentionDays,
  shouldShowRetentionNotice,
  friendRequestOutcome,
  inviteUsable,
  isHiddenByBlock,
  isHiddenFromList,
  isMuted,
  isSendable,
  isWithinHistory,
  rejectionCooledDown,
  shouldRememberDestination,
  sortConversations,
} from './rules';
import { displayAvatar, displayTitle } from '../hooks/chat';

const NOW = new Date('2026-07-29T12:00:00Z');
const daysAgo = (n: number) => new Date(NOW.getTime() - n * 86_400_000).toISOString();

const peer: UserSummary = { id: 2, name: '김온돌', avatar: '' };

const relation = (
  over: Partial<Friend & { reject_streak: number }> = {},
): Friend & { reject_streak: number } => ({
  user: peer,
  status: 'pending',
  outgoing: true,
  created_at: daysAgo(1),
  responded_at: null,
  reject_streak: 0,
  ...over,
});

const message = (over: Partial<Message> = {}): Message => ({
  id: 10,
  conversation_id: 1,
  sender_id: 2,
  sender_name: '김온돌',
  sender_avatar: '',
  content: '안녕',
  created_at: daysAgo(1),
  deleted_at: null,
  deleted_by: null,
  attachments: [],
  client_message_id: null,
  ...over,
});

const friendCtx = (over: Partial<Parameters<typeof friendRequestOutcome>[0]> = {}) => ({
  meId: 1,
  targetId: 2,
  existing: null,
  blocked: false,
  myFriendCount: 0,
  now: NOW,
  ...over,
});

describe('친구 요청 (§11-2)', () => {
  it('자기 자신에게는 요청할 수 없다', () => {
    expect(friendRequestOutcome(friendCtx({ targetId: 1 }))).toBe('self');
  });

  it('처음 보내는 요청은 pending 으로 남는다', () => {
    expect(friendRequestOutcome(friendCtx())).toBe('requested');
  });

  it('교차 요청은 즉시 성립한다 — 아니면 둘 다 상대의 수락을 기다린다', () => {
    const incoming = relation({ status: 'pending', outgoing: false });
    expect(friendRequestOutcome(friendCtx({ existing: incoming }))).toBe('accepted');
  });

  it('내가 이미 보낸 요청을 또 보내도 상태가 바뀌지 않는다 (멱등)', () => {
    const outgoing = relation({ status: 'pending', outgoing: true });
    expect(friendRequestOutcome(friendCtx({ existing: outgoing }))).toBe('requested');
  });

  it('이미 친구면 성공하되 아무것도 바꾸지 않는다', () => {
    expect(friendRequestOutcome(friendCtx({ existing: relation({ status: 'accepted' }) }))).toBe(
      'already_friends',
    );
  });

  it('차단이 친구보다 세다 — 차단 관계면 요청 자체가 거부된다', () => {
    expect(friendRequestOutcome(friendCtx({ blocked: true }))).toBe('blocked');
  });

  it('차단 판정이 상한 판정보다 먼저다 — "친구가 꽉 찼다"가 차단 사실을 흘리면 안 된다', () => {
    const outcome = friendRequestOutcome(friendCtx({ blocked: true, myFriendCount: MAX_FRIENDS }));
    expect(outcome).toBe('blocked');
  });

  it('거절이 3번 미만 연속이면 곧장 다시 요청할 수 있다 — 실수로 거절했을 수도 있다 (D-226)', () => {
    const once = relation({ status: 'rejected', outgoing: true, responded_at: daysAgo(1), reject_streak: 1 });
    expect(friendRequestOutcome(friendCtx({ existing: once }))).toBe('requested');

    const twice = relation({ status: 'rejected', outgoing: true, responded_at: daysAgo(1), reject_streak: 2 });
    expect(friendRequestOutcome(friendCtx({ existing: twice }))).toBe('requested');
  });

  it(`연속 ${FRIEND_REJECT_STRIKES}번째 거절부터 유예가 걸린다 — "패턴"으로 본다 (D-226)`, () => {
    const rejected = relation({
      status: 'rejected',
      outgoing: true,
      responded_at: daysAgo(1),
      reject_streak: FRIEND_REJECT_STRIKES,
    });
    expect(friendRequestOutcome(friendCtx({ existing: rejected }))).toBe('rejected_recently');
  });

  it(`연속 ${FRIEND_REJECT_STRIKES}번째부터라도 ${FRIEND_REREQUEST_DAYS}일이 지나면 다시 요청할 수 있다`, () => {
    const rejected = relation({
      status: 'rejected',
      outgoing: true,
      responded_at: daysAgo(FRIEND_REREQUEST_DAYS),
      reject_streak: FRIEND_REJECT_STRIKES,
    });
    expect(friendRequestOutcome(friendCtx({ existing: rejected }))).toBe('requested');
  });

  it('거절한 쪽이 먼저 요청하면 스트릭과 무관하게 유예 없이 즉시 성립한다 — 마음이 바뀐 경우다', () => {
    const iRejected = relation({
      status: 'rejected',
      outgoing: false,
      responded_at: daysAgo(0),
      reject_streak: 5,
    });
    expect(friendRequestOutcome(friendCtx({ existing: iRejected }))).toBe('requested');
  });

  it('친구 수 상한에 닿으면 더 받지 않는다', () => {
    expect(friendRequestOutcome(friendCtx({ myFriendCount: MAX_FRIENDS }))).toBe('limit_reached');
  });

  it('응답 시각이 없는 거절 행은 유예를 걸지 않는다 (데이터 결손에 잠기지 않는다)', () => {
    expect(rejectionCooledDown(relation({ status: 'rejected', responded_at: null }), NOW)).toBe(true);
  });
});

describe('차단 (§11-3)', () => {
  it('차단 상대의 메시지는 접힌다 — 지우지 않는다(대화 맥락에 구멍이 생긴다)', () => {
    expect(isHiddenByBlock(message({ sender_id: 2 }), [2])).toBe(true);
    expect(isHiddenByBlock(message({ sender_id: 3 }), [2])).toBe(false);
  });

  it('탈퇴 회원의 메시지(sender_id=null)는 차단 판정 대상이 아니다', () => {
    expect(isHiddenByBlock(message({ sender_id: null }), [2])).toBe(false);
  });

  it('차단 상대와는 direct 대화를 열 수 없다', () => {
    expect(canOpenDirect(2, [2])).toBe(false);
    expect(canOpenDirect(3, [2])).toBe(true);
  });
});

describe('메시지 (§11-4)', () => {
  it('본문도 첨부도 없으면 보낼 수 없다', () => {
    expect(isSendable('   ', 0)).toBe(false);
  });

  it('첨부만 있어도 보낼 수 있다 — 본문 CHECK 이 0자를 허용하도록 완화된다', () => {
    expect(isSendable('', 1)).toBe(true);
  });

  it('본문 상한을 넘으면 보낼 수 없다', () => {
    expect(isSendable('가'.repeat(MAX_MESSAGE_LENGTH), 0)).toBe(true);
    expect(isSendable('가'.repeat(MAX_MESSAGE_LENGTH + 1), 0)).toBe(false);
  });

  it('공지형 채널에서는 방장만 쓴다', () => {
    expect(canSendIn({ read_only: true }, 'member')).toBe(false);
    expect(canSendIn({ read_only: true }, 'owner')).toBe(true);
    expect(canSendIn({ read_only: false }, 'member')).toBe(true);
  });

  it('메시지는 본인 또는 방장이 지운다', () => {
    expect(canDeleteMessage(message({ sender_id: 1 }), 1, 'member')).toBe(true);
    expect(canDeleteMessage(message({ sender_id: 2 }), 1, 'member')).toBe(false);
    expect(canDeleteMessage(message({ sender_id: 2 }), 1, 'owner')).toBe(true);
  });

  it('이미 지워진 메시지는 다시 지우지 않는다', () => {
    expect(canDeleteMessage(message({ sender_id: 1, deleted_at: daysAgo(0) }), 1, 'owner')).toBe(false);
  });

  it('삭제된 메시지도 신고할 수 있다 — 지우고 도망가는 것을 막는 것이 스냅샷의 목적이다', () => {
    expect(canReportMessage(message({ sender_id: 2, deleted_at: daysAgo(0) }), 1)).toBe(true);
  });

  it('내 메시지는 신고 대상이 아니다', () => {
    expect(canReportMessage(message({ sender_id: 1 }), 1)).toBe(false);
  });
});

describe('열람 범위 (§11-4 2-11)', () => {
  it("'all' 이면 가입 전 메시지도 보인다 — 사적 그룹의 자연스러운 기본값", () => {
    expect(isWithinHistory({ created_at: daysAgo(10) }, 'all', daysAgo(1))).toBe(true);
  });

  it("'since_join' 이면 내가 들어오기 전 메시지는 보이지 않는다", () => {
    expect(isWithinHistory({ created_at: daysAgo(10) }, 'since_join', daysAgo(1))).toBe(false);
  });

  it('들어온 바로 그 순간의 메시지는 보인다 (경계 포함)', () => {
    const at = daysAgo(1);
    expect(isWithinHistory({ created_at: at }, 'since_join', at)).toBe(true);
  });
});

describe('보존 기간 (§11-6)', () => {
  it('둘 다 꺼져 있으면 무제한 — 뼈대 기본은 아무것도 지우지 않는다', () => {
    expect(effectiveRetentionDays(0, null)).toBe(0);
  });

  it('전역만 켜져 있으면 전역을 따른다', () => {
    expect(effectiveRetentionDays(90, null)).toBe(90);
  });

  it('대화별이 더 짧으면 대화별을 쓴다', () => {
    expect(effectiveRetentionDays(90, 30)).toBe(30);
  });

  it('대화별이 더 길어도 전역을 넘지 못한다 — 방장이 운영자의 상한을 뚫으면 정책이 아니다', () => {
    expect(effectiveRetentionDays(30, 365)).toBe(30);
  });

  it('전역이 꺼져 있으면 대화별 설정만으로도 켜진다', () => {
    expect(effectiveRetentionDays(0, 30)).toBe(30);
  });

  it('0 을 명시한 대화별 설정은 "무제한"이 아니라 미설정으로 본다 — 전역을 뚫는 수단이 되면 안 된다', () => {
    expect(effectiveRetentionDays(90, 0)).toBe(90);
  });

  it('보존이 켜져 있으면 안내를 띄운다 — 지워지는데 알리지 않으면 사고로 여긴다', () => {
    expect(shouldShowRetentionNotice(180, null)).toBe(true);
    expect(shouldShowRetentionNotice(0, 30)).toBe(true);
  });

  it('무제한이면 안내를 띄우지 않는다 — 일어나지 않는 일을 경고하면 다음 경고도 무시된다', () => {
    expect(shouldShowRetentionNotice(0, null)).toBe(false);
    expect(shouldShowRetentionNotice(0, 0)).toBe(false);
  });
});

describe('아바타 (§11-4 2-9)', () => {
  const peer = { user_id: 2, avatar: '/uploads/peer.png' };
  const mine = { user_id: 1, avatar: '/uploads/me.png' };

  it('1:1 은 상대의 사진을 쓴다 — 대화 자신의 아바타가 없다', () => {
    expect(displayAvatar({ kind: 'direct', avatar: '', participants: [mine, peer] }, 1)).toBe(
      '/uploads/peer.png',
    );
  });

  it('그룹·채널은 대화의 아바타를 쓴다 — 참여자 사진을 빌리면 방장이 바뀔 때 얼굴이 바뀐다', () => {
    const c = { kind: 'group', avatar: '/uploads/g.png', participants: [mine, peer] };
    expect(displayAvatar(c, 1)).toBe('/uploads/g.png');
    expect(displayAvatar({ ...c, kind: 'channel' }, 1)).toBe('/uploads/g.png');
  });

  it('제목과 같은 예외를 쓴다 — 어긋나면 이름은 상대인데 사진은 빈 줄이 된다', () => {
    const direct = {
      kind: 'direct',
      title: '',
      avatar: '',
      participants: [
        { ...mine, name: '나' },
        { ...peer, name: '김온돌' },
      ],
    };
    expect(displayTitle(direct, 1)).toBe('김온돌');
    expect(displayAvatar(direct, 1)).toBe('/uploads/peer.png');
  });

  it('상대가 사진을 안 올렸으면 빈 문자열 — 화면이 이름 첫 글자로 대신 그린다', () => {
    expect(
      displayAvatar({ kind: 'direct', avatar: '', participants: [mine, { user_id: 2, avatar: '' }] }, 1),
    ).toBe('');
  });
});

describe('초대 링크 (§11-5)', () => {
  const invite = (over: Partial<Parameters<typeof inviteUsable>[0]> = {}) => ({
    expires_at: daysAgo(-7),
    max_uses: null,
    used_count: 0,
    revoked_at: null,
    ...over,
  });

  it('유효한 링크는 쓸 수 있다', () => {
    expect(inviteUsable(invite(), NOW)).toBe(true);
  });

  it('만료된 링크는 못 쓴다 — 만료는 선택이 아니라 필수다', () => {
    expect(inviteUsable(invite({ expires_at: daysAgo(1) }), NOW)).toBe(false);
  });

  it('폐기된 링크는 못 쓴다', () => {
    expect(inviteUsable(invite({ revoked_at: daysAgo(0) }), NOW)).toBe(false);
  });

  it('사용 횟수 상한에 닿으면 못 쓴다', () => {
    expect(inviteUsable(invite({ max_uses: 3, used_count: 3 }), NOW)).toBe(false);
    expect(inviteUsable(invite({ max_uses: 3, used_count: 2 }), NOW)).toBe(true);
  });

  it('차단당한 사람은 링크로도 못 들어온다 — 차단이 링크보다 세다', () => {
    expect(canAcceptInvite(invite(), NOW, true)).toBe(false);
    expect(canAcceptInvite(invite(), NOW, false)).toBe(true);
  });
});

describe('참여자 상한 (§16-3-A, D-221)', () => {
  it('그룹은 100명에서 멈춘다', () => {
    expect(canAdmitParticipant('group', 99)).toBe(true);
    expect(canAdmitParticipant('group', 100)).toBe(false);
  });

  it('채널은 정원을 안 정하면 그룹과 같은 전역 상한(100명)을 탄다 — 예전엔 무제한이었다', () => {
    expect(canAdmitParticipant('channel', 99)).toBe(true);
    expect(canAdmitParticipant('channel', 100)).toBe(false);
  });

  it('방장이 정원을 정하면 그 값을 쓴다 — 전역 상한보다 좁게도 넓게도 못 벗어난다', () => {
    expect(canAdmitParticipant('channel', 19, 20)).toBe(true);
    expect(canAdmitParticipant('channel', 20, 20)).toBe(false);
    // 100을 넘겨 불러도 전역 상한(100)에서 멈춘다.
    expect(canAdmitParticipant('channel', 99, 500)).toBe(true);
    expect(canAdmitParticipant('channel', 100, 500)).toBe(false);
  });

  it('1:1 대화는 참여자를 바꿀 수 없다', () => {
    expect(canAdmitParticipant('direct', 1)).toBe(false);
  });
});

describe('effectiveCapacity (§16-3-A, D-221)', () => {
  it('정원이 없으면 전역 상한이다', () => {
    expect(effectiveCapacity(null)).toBe(100);
    expect(effectiveCapacity(undefined)).toBe(100);
  });

  it('정원이 있으면 그 값과 전역 상한 중 더 작은 쪽이다', () => {
    expect(effectiveCapacity(20)).toBe(20);
    expect(effectiveCapacity(500)).toBe(100);
  });

  it('0 이하는 "정원 없음"과 같게 다룬다', () => {
    expect(effectiveCapacity(0)).toBe(100);
    expect(effectiveCapacity(-5)).toBe(100);
  });
});

describe('generateRoomSlug (§16-3-A)', () => {
  it('서버 normalize_slug 가 받아주는 형식으로 만든다 — 소문자·숫자·하이픈만, 3~30자', () => {
    const slug = generateRoomSlug();
    expect(slug.length).toBeGreaterThanOrEqual(3);
    expect(slug.length).toBeLessThanOrEqual(30);
    expect(slug).toMatch(/^[a-z0-9-]+$/);
    expect(slug.startsWith('-')).toBe(false);
    expect(slug.endsWith('-')).toBe(false);
  });

  it('매번 다른 값을 만든다', () => {
    expect(generateRoomSlug()).not.toBe(generateRoomSlug());
  });
});

describe('대화별 설정 (§11-4 2-6)', () => {
  const settings = (over: Partial<{ muted_until: string | null; pinned_at: string | null; hidden_at: string | null }> = {}) => ({
    muted_until: null,
    pinned_at: null,
    hidden_at: null,
    ...over,
  });

  it('muted_until 이 미래면 알림이 꺼진 상태다', () => {
    expect(isMuted(settings({ muted_until: daysAgo(-1) }), NOW)).toBe(true);
  });

  it('지난 시각은 자동으로 풀린다 — 켜는 동작을 따로 요구하지 않는다', () => {
    expect(isMuted(settings({ muted_until: daysAgo(1) }), NOW)).toBe(false);
  });

  it('설정하지 않았으면 알림은 켜진 상태다', () => {
    expect(isMuted(settings(), NOW)).toBe(false);
  });

  it('숨긴 뒤 새 메시지가 없으면 목록에서 감춘다', () => {
    expect(isHiddenFromList(settings({ hidden_at: daysAgo(1) }), daysAgo(2))).toBe(true);
  });

  it('숨긴 뒤 새 메시지가 오면 목록으로 돌아온다 — 숨김은 나가기가 아니다', () => {
    expect(isHiddenFromList(settings({ hidden_at: daysAgo(2) }), daysAgo(1))).toBe(false);
  });

  it('메시지가 하나도 없는 대화는 숨긴 채로 남는다', () => {
    expect(isHiddenFromList(settings({ hidden_at: daysAgo(1) }), null)).toBe(true);
  });

  it('숨기지 않았으면 감추지 않는다', () => {
    expect(isHiddenFromList(settings(), daysAgo(9))).toBe(false);
  });

  it('고정한 대화가 먼저, 그다음 최근 활동순', () => {
    const cards = [
      { id: 1, updated_at: daysAgo(0), my_settings: settings() },
      { id: 2, updated_at: daysAgo(5), my_settings: settings({ pinned_at: daysAgo(3) }) },
      { id: 3, updated_at: daysAgo(2), my_settings: settings() },
    ];
    expect(sortConversations(cards).map((c) => c.id)).toEqual([2, 1, 3]);
  });

  it('고정끼리는 나중에 고정한 것이 위 — 가장 최근 의도를 존중한다', () => {
    const cards = [
      { id: 1, updated_at: daysAgo(0), my_settings: settings({ pinned_at: daysAgo(5) }) },
      { id: 2, updated_at: daysAgo(9), my_settings: settings({ pinned_at: daysAgo(1) }) },
    ];
    expect(sortConversations(cards).map((c) => c.id)).toEqual([2, 1]);
  });
});

describe('딥링크 × 인증 게이트 (§11-7 M9 잔여, D-216)', () => {
  it('인증 그룹 밖의 경로는 기억한다 — 초대·대화방 등 어떤 딥링크든 대상이다', () => {
    expect(shouldRememberDestination('/invite/abc123', false)).toBe(true);
    expect(shouldRememberDestination('/chat/42', false)).toBe(true);
  });

  it('이미 인증 그룹(로그인 화면 자체)이면 기억하지 않는다 — 로그인 화면으로 되돌아가면 안 된다', () => {
    expect(shouldRememberDestination('/login', true)).toBe(false);
  });

  it('빈 경로는 기억하지 않는다', () => {
    expect(shouldRememberDestination('', false)).toBe(false);
  });

  it('기억해 둔 목적지가 있으면 로그인 뒤 그리로 돌아간다', () => {
    expect(destinationAfterLogin('/invite/abc123')).toBe('/invite/abc123');
  });

  it('기억해 둔 것이 없으면(첫 실행 등) 대화 목록이 기본값이다', () => {
    expect(destinationAfterLogin(null)).toBe('/(tabs)');
    expect(destinationAfterLogin('')).toBe('/(tabs)');
  });
});
