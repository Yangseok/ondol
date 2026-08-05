/**
 * 목업 데이터 저장소 (D-170) — **서버 없이 화면을 완성하기 위한 인메모리 DB**.
 *
 * 서버 스키마(`chat_*` 테이블)와 같은 모양으로 들고 있고, 규칙도 같은 것을 흉내 낸다:
 * 안읽음은 읽음 커서 뒤의 남이 보낸 메시지, 커서는 뒤로 가지 않는다, 방장이 나가면 승계.
 * 화면이 "서버가 붙으면 달라지는 동작"에 기대지 않게 하려는 것이다.
 *
 * 이 파일은 API 를 붙이는 시점에 **통째로 지워진다** — 화면 코드는 건드리지 않는다.
 */
import type {
  Attachment,
  BlockedUser,
  ChatPolicy,
  Conversation,
  ConversationCard,
  ConversationSettingsPatch,
  ConversationUpdatePatch,
  ChannelCard,
  ChannelSort,
  Invite,
  InvitePreview,
  ConversationDetail,
  CreatedConversation,
  Device,
  Friend,
  FriendListFilter,
  FriendStatus,
  Message,
  MessageSearchHit,
  MyConversationSettings,
  Participant,
  RemovalResult,
  ReportInput,
  ReportReceipt,
  UserSummary,
} from '../api/types';
import {
  canAcceptInvite,
  canAdmitParticipant,
  friendRequestOutcome,
  generateRoomSlug,
  inviteUsable,
  isWithinHistory,
  type FriendRequestOutcome,
} from './rules';

export const ME: UserSummary = { id: 1, name: '나', avatar: '' };

interface MockUser extends UserSummary {
  username: string;
}

/**
 * 목업 프로필 이미지 — 8×8 단색 PNG 를 data URI 로 둔다.
 *
 * 외부 주소를 쓰지 않는 이유: 목업은 **네트워크 없이도** 화면이 나와야 하고(그게 목업의 이유다),
 * 원격 이미지를 참조하면 그 호스트가 죽는 날 화면이 함께 죽는다. 실서버에서는 서버가 주는
 * 상대 경로(`/uploads/...`)가 오고 `absoluteUrl` 이 붙인다 — 두 경로 모두 `Avatar` 가 받는다.
 */
const swatch = (base64: string) => `data:image/png;base64,${base64}`;
const BLUE = swatch(
  'iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAYAAADED76LAAAAFklEQVR42mNkYPjPwMDAwMgABQwMDAwAEIQBGvXWmYQAAAAASUVORK5CYII=',
);
const GREEN = swatch(
  'iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAYAAADED76LAAAAFklEQVR42mNkYGD4z8DAwMDIAAUMDAwMABCEARr11pmEAAAAAElFTkSuQmCC',
);

/** 일부만 사진이 있다 — 대체 표시(이름 첫 글자)가 실제로 쓰이는지 함께 보이도록. */
const USERS: MockUser[] = [
  ME as MockUser,
  { id: 2, name: '김온돌', username: 'ondol', avatar: BLUE },
  { id: 3, name: '이보리', username: 'bori', avatar: GREEN },
  { id: 4, name: '박수민', username: 'sumin', avatar: '' },
  { id: 5, name: '최지호', username: 'jiho', avatar: '' },
  { id: 6, name: '정하늘', username: 'haneul', avatar: '' },
];

/**
 * 전역 채팅 정책 (§11-6) — 서버 `site_settings` 의 두 값에 대응한다. 대화별 축은 D-227에서
 * 없앴다 — 이 값 하나가 전 대화에 그대로 적용된다.
 *
 * `retention_days` 를 0 이 아닌 값으로 두어 안내가 실제로 보이게 한다. 뼈대 기본값은
 * 0(무제한).
 *
 * `retention_mode` 를 `'anonymize'` 로 바꾸면 안내 문구가 "본문만 지워진다"로 갈린다.
 */
export const mockPolicy: ChatPolicy = { retention_days: 180, retention_mode: 'hard' };

/**
 * 서버 행 + 목업만 아는 것(읽음 커서·내 설정). `Conversation` 을 **상속**해 두면
 * 계약에 필드가 늘 때 여기서 컴파일이 깨진다 — 그게 드리프트 방어다 (§11-0).
 */
interface MockConversation extends Conversation {
  participants: Participant[];
  /** user_id → 마지막으로 읽은 메시지 id */
  cursors: Record<number, number>;
  /** 목업의 사용자는 ME 하나뿐이라 대화당 하나로 둔다 */
  settings: MyConversationSettings;
}

/** 계약 기본값을 한 곳에서 채운다 — 시드마다 새 필드를 적지 않도록. */
function conv(
  seed: Pick<MockConversation, 'id' | 'kind' | 'created_at' | 'updated_at' | 'participants'> &
    Partial<MockConversation>,
): MockConversation {
  return {
    title: '',
    avatar: '',
    visibility: 'private',
    slug: null,
    read_only: false,
    // 공개 채널만 가입 이후로 제한한다 (§11-4 2-11).
    history_visibility: seed.kind === 'channel' ? 'since_join' : 'all',
    max_members: null,
    locked: false,
    cursors: {},
    settings: { muted_until: null, pinned_at: null, hidden_at: null },
    ...seed,
  };
}

const minutesAgo = (n: number) => new Date(Date.now() - n * 60_000).toISOString();

/**
 * 내 기기 (§12-2, D-172) — 실서버에서는 로그인 요청의 `device` 필드로 등록되지만, 목업은
 * 등록 왕복이 없으므로 앱이 들고 있는 device_id로 "지금 이 기기" 행을 하나 미리 심어 둔다.
 * 나머지는 다른 기기에서 로그인한 것처럼 보이도록 시드로 채운다.
 */
let mockDeviceRows: Device[] = [
  {
    device_id: '__mock_current__',
    platform: 'ios',
    model: 'iPhone 15 (시뮬레이터)',
    os_version: '17.2',
    app_version: '1.0.0',
    label: '',
    first_seen_at: minutesAgo(20000),
    last_seen_at: minutesAgo(3),
    current: true,
  },
  {
    device_id: 'mock-android-1',
    platform: 'android',
    model: 'Pixel 8',
    os_version: '14',
    app_version: '1.0.0',
    label: '회사 폰',
    first_seen_at: minutesAgo(50000),
    last_seen_at: minutesAgo(4000),
    current: false,
  },
];

export const mockDevices = {
  /** `myDeviceId` — 앱이 들고 있는 실제 device_id 를 "지금 기기" 시드 행에 **한 번 박아 둔다**
   *  (그 뒤로는 이 값으로 rename/revoke 를 호출해도 같은 행을 가리킨다). */
  async list(myDeviceId: string): Promise<Device[]> {
    await delay(150);
    if (myDeviceId) {
      const cur = mockDeviceRows.find((d) => d.current);
      if (cur) cur.device_id = myDeviceId;
    }
    return [...mockDeviceRows].sort((a, b) => b.last_seen_at.localeCompare(a.last_seen_at));
  },
  async rename(deviceId: string, label: string): Promise<void> {
    await delay(120);
    mockDeviceRows = mockDeviceRows.map((d) => (d.device_id === deviceId ? { ...d, label } : d));
  },
  async revoke(deviceId: string): Promise<void> {
    await delay(120);
    mockDeviceRows = mockDeviceRows.filter((d) => d.device_id !== deviceId);
  },
};

const participant = (u: UserSummary, role: 'owner' | 'member', joinedMinutesAgo: number): Participant => ({
  user_id: u.id,
  name: u.name,
  avatar: u.avatar,
  role,
  joined_at: minutesAgo(joinedMinutesAgo),
});

const user = (id: number): MockUser => USERS.find((u) => u.id === id) ?? (ME as MockUser);

/** 방금 들어온 멤버 한 줄 */
const joinedNow = (id: number, at: string): Participant => ({
  user_id: id,
  name: user(id).name,
  avatar: user(id).avatar,
  role: 'member',
  joined_at: at,
});

let conversations: MockConversation[] = [
  conv({
    id: 1,
    kind: 'group',
    title: '온돌 스터디',
    created_at: minutesAgo(6000),
    updated_at: minutesAgo(4),
    participants: [
      participant(user(2), 'owner', 6000),
      participant(ME, 'member', 5800),
      participant(user(3), 'member', 5000),
      participant(user(4), 'member', 900),
    ],
    cursors: { 1: 3 },
  }),
  conv({
    id: 2,
    kind: 'direct',
    title: '',
    created_at: minutesAgo(2000),
    updated_at: minutesAgo(45),
    participants: [participant(ME, 'owner', 2000), participant(user(3), 'member', 2000)],
    cursors: { 1: 999 },
  }),
  conv({
    id: 3,
    kind: 'direct',
    title: '',
    created_at: minutesAgo(800),
    updated_at: minutesAgo(300),
    participants: [participant(user(5), 'owner', 800), participant(ME, 'member', 800)],
    cursors: {},
  }),
  conv({
    id: 4,
    kind: 'group',
    title: '주말 등산',
    created_at: minutesAgo(20000),
    updated_at: minutesAgo(1500),
    participants: [
      participant(ME, 'owner', 20000),
      participant(user(4), 'member', 20000),
      participant(user(6), 'member', 19000),
    ],
    cursors: { 1: 999 },
  }),
];

let messages: Message[] = [
  msg(1, 1, 2, '이번 주 스터디는 목요일 저녁으로 옮길까요?', 300),
  msg(2, 1, 3, '저는 좋습니다. 장소는 그대로인가요?', 240),
  msg(3, 1, 1, '네, 같은 카페로 하시죠.', 200),
  msg(4, 1, 4, '늦게 합류할 것 같아요. 8시쯤 도착합니다.', 30),
  msg(5, 1, 2, '천천히 오세요. 자료는 미리 올려둘게요.', 4),

  msg(6, 2, 3, '보내주신 문서 잘 받았습니다.', 200),
  msg(7, 2, 1, '확인 감사합니다. 수정 사항 있으면 알려주세요.', 120),
  msg(8, 2, 3, '오탈자 두 곳만 고치면 될 것 같아요.', 45),

  msg(9, 3, 5, '안녕하세요! 지난번 문의 건으로 연락드립니다.', 400),
  msg(10, 3, 5, '편하실 때 답변 부탁드려요.', 300),

  msg(11, 4, 6, '토요일 날씨 좋다고 하네요.', 1600),
  msg(12, 4, 1, '그럼 예정대로 진행하겠습니다.', 1500),
];

function msg(
  id: number,
  conversation_id: number,
  sender_id: number,
  content: string,
  minutes: number,
): Message {
  return {
    id,
    conversation_id,
    sender_id,
    sender_name: user(sender_id).name,
    sender_avatar: user(sender_id).avatar,
    content,
    created_at: minutesAgo(minutes),
    deleted_at: null,
    deleted_by: null,
    attachments: [],
    client_message_id: null,
  };
}

let nextMessageId = 100;
let nextConversationId = 10;

/** 오프라인 전송 큐(§11-4 2-8) 목업 트리거 — 이 본문 그대로 보내면 첫 시도만 실패한다. */
export const NETWORK_FAIL_TRIGGER = '__offline__';
const failedOnce = new Set<string>();

/** 서버의 `is_unread` 와 같은 규칙 — 커서보다 뒤이고 내가 보낸 것이 아닌 메시지. */
function unreadOf(c: MockConversation, me: number): number {
  const cursor = c.cursors[me] ?? 0;
  return messages.filter((m) => m.conversation_id === c.id && m.id > cursor && m.sender_id !== me).length;
}

function lastMessageOf(id: number): Message | null {
  const list = messages.filter((m) => m.conversation_id === id);
  return list.length ? list[list.length - 1] : null;
}

function toCard(c: MockConversation, me: number): ConversationCard {
  const { cursors: _cursors, settings, ...row } = c;
  return {
    ...row,
    last_message: lastMessageOf(c.id),
    unread: unreadOf(c, me),
    my_role: c.participants.find((p) => p.user_id === me)?.role ?? 'member',
    my_settings: settings,
  };
}

/** 네트워크가 있는 척 — 로딩 상태가 화면에서 실제로 보이도록 짧은 지연을 준다. */
const delay = (ms = 220) => new Promise<void>((r) => setTimeout(r, ms));

export const mockDb = {
  async listConversations(me: number): Promise<ConversationCard[]> {
    await delay();
    return [...conversations]
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at))
      .map((c) => toCard(c, me));
  },

  async conversation(id: number, me: number): Promise<ConversationDetail> {
    await delay(120);
    const c = conversations.find((x) => x.id === id);
    if (!c) throw new Error('not_found');
    const { cursors: _cursors, settings, ...row } = c;
    return {
      ...row,
      my_role: c.participants.find((p) => p.user_id === me)?.role ?? 'member',
      unread: unreadOf(c, me),
      my_settings: settings,
      my_joined_at: c.participants.find((p) => p.user_id === me)?.joined_at ?? c.created_at,
    };
  },

  async messages(id: number, before: number | null, limit: number): Promise<Message[]> {
    await delay(160);
    // 서버와 같은 **최신순 커서 페이지네이션**: before 보다 작은 id 를 limit 건.
    const all = messages
      .filter((m) => m.conversation_id === id && (before === null || m.id < before))
      .sort((a, b) => b.id - a.id);
    return all.slice(0, limit);
  },

  /**
   * `clientMessageId`(§11-4 2-8)가 이미 이 대화에 있으면 **새로 만들지 않고 그 행을
   * 그대로 돌려준다** — 서버의 `UNIQUE(conversation_id, client_message_id)` + 선점(D-148)을
   * 목업에서도 미러링한다. 재시도가 실제로는 이미 도착했던 전송이어도 두 번 남지 않는다.
   *
   * 본문이 `NETWORK_FAIL_TRIGGER` 면 **네트워크 실패를 흉내 낸다**(`ApiClientError`가 아닌
   * 평범한 `Error`) — 오프라인 전송 큐(2-8)는 실패 경로가 진짜 어려운 부분이라, 로그인의
   * `MOCK_TRIGGERS`(authClient.ts)와 같은 이유로 목업이 그 경로를 낼 수 있어야 한다.
   * 이 표도 실서버 연결과 동시에 사라진다(파일째 교체).
   */
  async send(id: number, me: number, content: string, clientMessageId?: string): Promise<Message> {
    await delay(150);
    // 같은 client_message_id 의 **첫 시도만** 실패한다 — 재시도(같은 id, 2번째 호출)는
    // 성공해야 "재전송이 실제로 되는지"까지 확인할 수 있다.
    if (content.trim() === NETWORK_FAIL_TRIGGER && clientMessageId && !failedOnce.has(clientMessageId)) {
      failedOnce.add(clientMessageId);
      throw new Error('network_error');
    }
    if (clientMessageId) {
      const dup = messages.find((m) => m.conversation_id === id && m.client_message_id === clientMessageId);
      if (dup) return dup;
    }
    const trimmed = content.trim();
    if (!trimmed) throw new Error('empty_content');
    const m: Message = {
      id: ++nextMessageId,
      conversation_id: id,
      sender_id: me,
      sender_name: user(me).name,
      sender_avatar: user(me).avatar,
      content: trimmed,
      created_at: new Date().toISOString(),
      deleted_at: null,
      deleted_by: null,
      attachments: [],
      client_message_id: clientMessageId ?? null,
    };
    messages = [...messages, m];
    const c = conversations.find((x) => x.id === id);
    if (c) c.updated_at = m.created_at;
    return m;
  },

  async markRead(id: number, me: number, upTo: number): Promise<number | null> {
    await delay(80);
    const c = conversations.find((x) => x.id === id);
    if (!c) throw new Error('not_found');
    // 서버 규칙 그대로: 존재하는 마지막 메시지를 넘지 않고, 뒤로도 가지 않는다.
    const latest = lastMessageOf(id)?.id ?? 0;
    const capped = Math.min(upTo, latest);
    const current = c.cursors[me] ?? 0;
    c.cursors[me] = Math.max(current, capped);
    return c.cursors[me] || null;
  },

  async unreadTotal(me: number): Promise<number> {
    await delay(80);
    return conversations.reduce((sum, c) => sum + unreadOf(c, me), 0);
  },

  async searchUsers(q: string, me: number): Promise<UserSummary[]> {
    await delay(140);
    const needle = q.trim().toLowerCase();
    if (!needle) return [];
    return USERS.filter(
      (u) => u.id !== me && (u.name.toLowerCase().includes(needle) || u.username?.toLowerCase().includes(needle)),
    ).map(({ id, name, avatar }) => ({ id, name, avatar }));
  },

  async createConversation(
    me: number,
    kind: 'direct' | 'group',
    title: string,
    participantIds: number[],
  ): Promise<CreatedConversation> {
    await delay(200);
    const peers = [...new Set(participantIds.filter((id) => id !== me))];
    if (kind === 'direct') {
      if (peers.length !== 1) throw new Error('direct_needs_one_peer');
      // 서버의 direct_key UNIQUE 와 같은 결과 — 있으면 새로 만들지 않는다.
      const existing = conversations.find(
        (c) =>
          c.kind === 'direct' &&
          c.participants.length === 2 &&
          c.participants.some((p) => p.user_id === me) &&
          c.participants.some((p) => p.user_id === peers[0]),
      );
      if (existing) {
        const detail = await this.conversation(existing.id, me);
        return { ...detail, created: false };
      }
    } else if (peers.length === 0) {
      throw new Error('group_needs_peer');
    }

    const now = new Date().toISOString();
    const created = conv({
      id: ++nextConversationId,
      kind,
      title: kind === 'group' ? title.trim() : '',
      created_at: now,
      updated_at: now,
      participants: [
        { user_id: me, name: user(me).name, avatar: user(me).avatar, role: 'owner', joined_at: now },
        ...peers.map((id) => joinedNow(id, now)),
      ],
    });
    conversations = [created, ...conversations];
    const detail = await this.conversation(created.id, me);
    return { ...detail, created: true };
  },

  async invite(id: number, userIds: number[]): Promise<number[]> {
    await delay(160);
    const c = conversations.find((x) => x.id === id);
    if (!c) throw new Error('not_found');
    const now = new Date().toISOString();
    const added = userIds.filter((uid) => !c.participants.some((p) => p.user_id === uid));
    c.participants = [...c.participants, ...added.map((uid) => joinedNow(uid, now))];
    return added;
  },

  async removeParticipant(id: number, target: number, me: number): Promise<RemovalResult> {
    await delay(160);
    const c = conversations.find((x) => x.id === id);
    if (!c) throw new Error('not_found');
    const targetRole = c.participants.find((p) => p.user_id === target)?.role;
    c.participants = c.participants.filter((p) => p.user_id !== target);

    if (c.participants.length === 0) {
      conversations = conversations.filter((x) => x.id !== id);
      messages = messages.filter((m) => m.conversation_id !== id);
      return { removed: target, left: target === me, new_owner: null, conversation_deleted: true };
    }
    let newOwner: number | null = null;
    if (targetRole === 'owner') {
      // 서버와 같은 승계 규칙 — 가장 먼저 들어온 남은 참여자.
      const successor = [...c.participants].sort((a, b) => a.joined_at.localeCompare(b.joined_at))[0];
      successor.role = 'owner';
      newOwner = successor.user_id;
    }
    return { removed: target, left: target === me, new_owner: newOwner, conversation_deleted: false };
  },
};

// ── 친구 (§11-2) ──────────────────────────────────────────────────────────────

/**
 * 서버 `chat_friends` 와 같은 모양 — **행은 하나**다(양방향 미러링 아님).
 * 방향은 `requester_id` 가 갖는다: 화면이 "내가 보낸 요청"과 "받은 요청"을 구분해야 한다.
 */
interface MockFriendRow {
  requester_id: number;
  addressee_id: number;
  status: FriendStatus;
  created_at: string;
  responded_at: string | null;
  /** 연속 거절 횟수(D-226) — `Friend`(API 응답)엔 없다, 목업 판정에만 쓴다. */
  reject_streak: number;
}

let friends: MockFriendRow[] = [
  { requester_id: 1, addressee_id: 2, status: 'accepted', created_at: minutesAgo(20000), responded_at: minutesAgo(19000), reject_streak: 0 },
  { requester_id: 3, addressee_id: 1, status: 'accepted', created_at: minutesAgo(15000), responded_at: minutesAgo(14000), reject_streak: 0 },
  // 받은 요청 — 요청함 배지가 보이도록
  { requester_id: 4, addressee_id: 1, status: 'pending', created_at: minutesAgo(600), responded_at: null, reject_streak: 0 },
  { requester_id: 5, addressee_id: 1, status: 'pending', created_at: minutesAgo(120), responded_at: null, reject_streak: 0 },
  // 내가 보낸 요청
  { requester_id: 1, addressee_id: 6, status: 'pending', created_at: minutesAgo(300), responded_at: null, reject_streak: 0 },
];

/** 차단 목록 (§11-3) — 화면은 묶음 3에서 붙지만, **규칙은 지금부터 이 값을 본다**. */
let blocks: number[] = [];

/** 나와 상대 사이의 관계 한 행 — 없으면 null. */
function edge(me: number, other: number): MockFriendRow | null {
  return (
    friends.find(
      (f) =>
        (f.requester_id === me && f.addressee_id === other) ||
        (f.requester_id === other && f.addressee_id === me),
    ) ?? null
  );
}

function toFriend(row: MockFriendRow, me: number): Friend {
  const otherId = row.requester_id === me ? row.addressee_id : row.requester_id;
  const u = user(otherId);
  return {
    user: { id: u.id, name: u.name, avatar: u.avatar },
    status: row.status,
    outgoing: row.requester_id === me,
    created_at: row.created_at,
    responded_at: row.responded_at,
  };
}

export const mockFriends = {
  async list(me: number, filter: FriendListFilter): Promise<Friend[]> {
    await delay(160);
    return friends
      .filter((f) => f.requester_id === me || f.addressee_id === me)
      .map((f) => toFriend(f, me))
      .filter((f) => {
        if (filter === 'accepted') return f.status === 'accepted';
        if (filter === 'incoming') return f.status === 'pending' && !f.outgoing;
        return f.status === 'pending' && f.outgoing;
      })
      .sort((a, b) => a.user.name.localeCompare(b.user.name));
  },

  /** 받은 요청 수 — 탭 배지. */
  async pendingCount(me: number): Promise<number> {
    await delay(80);
    return friends.filter((f) => f.addressee_id === me && f.status === 'pending').length;
  },

  /**
   * 요청 — 판정은 **`rules.ts` 가 한다**(§11-0 방어 3). 목업이 자기 규칙을 따로 쓰면
   * 화면이 서버와 다른 답에 익숙해진다.
   */
  async request(me: number, targetId: number): Promise<FriendRequestOutcome> {
    await delay(200);
    const existing = edge(me, targetId);
    const outcome = friendRequestOutcome({
      meId: me,
      targetId,
      existing: existing ? { ...toFriend(existing, me), reject_streak: existing.reject_streak } : null,
      blocked: blocks.includes(targetId),
      myFriendCount: friends.filter(
        (f) => f.status === 'accepted' && (f.requester_id === me || f.addressee_id === me),
      ).length,
      now: new Date(),
    });

    const now = new Date().toISOString();
    if (outcome === 'requested') {
      if (existing) {
        // 거절 뒤 재요청 — 방향을 요청한 쪽으로 돌리고 다시 pending 으로.
        // `reject_streak` 은 건드리지 않는다 — 지금까지 몇 번 거절당했는지의 기억은
        // 유예 재계산(연속 3번부터, D-226)에만 쓰이고, 되살리기 자체가 그 기억을 지우진 않는다.
        existing.requester_id = me;
        existing.addressee_id = targetId;
        existing.status = 'pending';
        existing.created_at = now;
        existing.responded_at = null;
      } else {
        friends = [
          ...friends,
          { requester_id: me, addressee_id: targetId, status: 'pending', created_at: now, responded_at: null, reject_streak: 0 },
        ];
      }
    } else if (outcome === 'accepted' && existing) {
      // 교차 요청 — **새 행을 만들지 않고** 그 행이 성립한다. 스트릭도 리셋 — 성사됐으니
      // 과거 거절 횟수는 다음 관계 판정에 영향을 주면 안 된다.
      existing.status = 'accepted';
      existing.responded_at = now;
      existing.reject_streak = 0;
    }
    return outcome;
  },

  async accept(me: number, userId: number): Promise<void> {
    await delay(160);
    const row = edge(me, userId);
    if (!row || row.status !== 'pending' || row.requester_id === me) throw new Error('not_pending');
    row.status = 'accepted';
    row.responded_at = new Date().toISOString();
    row.reject_streak = 0;
  },

  async reject(me: number, userId: number): Promise<void> {
    await delay(160);
    const row = edge(me, userId);
    if (!row || row.status !== 'pending' || row.requester_id === me) throw new Error('not_pending');
    // 거절은 행을 **남긴다** — 지우면 즉시 재요청이 가능해 거절이 무의미해진다.
    row.status = 'rejected';
    row.responded_at = new Date().toISOString();
    row.reject_streak += 1;
  },

  /** 내가 보낸 요청 취소 · 친구 끊기 — 둘 다 행을 지운다(취소는 흔적을 남길 이유가 없다). */
  async remove(me: number, userId: number): Promise<void> {
    await delay(160);
    friends = friends.filter((f) => f !== edge(me, userId));
  },

  /** 차단 목록 — 묶음 3에서 화면이 붙는다. */
  blockedIds: () => blocks,
  setBlocked: (ids: number[]) => {
    blocks = ids;
  },
};

// ── 신고 · 차단 (§11-3) ───────────────────────────────────────────────────────

let reports: (ReportInput & { id: number; created_at: string })[] = [];
let nextReportId = 1;

export const mockModeration = {
  /**
   * 신고 — 서버는 **신고 시점의 메시지 사본**(대상 ± 앞뒤 5건)을 함께 저장한다.
   * 목업은 사본을 만들지 않지만(화면이 쓰지 않는다) 접수 결과의 모양은 같게 돌려준다.
   */
  async report(input: ReportInput): Promise<ReportReceipt> {
    await delay(240);
    const receipt = { id: ++nextReportId, created_at: new Date().toISOString() };
    reports = [...reports, { ...input, ...receipt }];
    return receipt;
  },

  async listBlocks(): Promise<BlockedUser[]> {
    await delay(140);
    return blocks.map((id) => ({
      user: { id, name: user(id).name, avatar: user(id).avatar },
      created_at: minutesAgo(10),
    }));
  },

  /**
   * 차단 — **친구 관계도 함께 해제한다**(§11-3: 차단이 친구보다 세다).
   * 차단 사실은 상대에게 알리지 않는다 — 알리면 우회 계정을 만드는 신호가 된다.
   */
  async block(userId: number): Promise<void> {
    await delay(180);
    if (!blocks.includes(userId)) blocks = [...blocks, userId];
    friends = friends.filter((f) => f.requester_id !== userId && f.addressee_id !== userId);
  },

  async unblock(userId: number): Promise<void> {
    await delay(180);
    blocks = blocks.filter((id) => id !== userId);
  },
};

// ── 첨부 · 삭제 · 제목 변경 · 검색 (§11-4) ────────────────────────────────────

let nextAttachmentId = 1;

export const mockRoom = {
  /**
   * 첨부 업로드 (2-1) — 서버는 **2단계**다: 먼저 파일을 올려 id 를 받고, 그 id 로 메시지를 보낸다.
   * 전송이 실패해 재시도할 때 **파일을 다시 올리지 않기 위해서**다.
   */
  async uploadAttachment(uri: string, mime: string, size: number): Promise<Attachment> {
    await delay(300);
    return {
      id: ++nextAttachmentId,
      message_id: null,
      path: uri,
      mime,
      size,
      width: null,
      height: null,
      thumb_path: null,
    };
  },

  /** 첨부를 달아 보낸다 — 본문은 비어 있어도 된다(둘 다 비면 도메인 규칙이 막는다). */
  async sendWithAttachments(id: number, me: number, content: string, attachments: Attachment[]): Promise<Message> {
    await delay(180);
    const m: Message = {
      id: ++nextMessageId,
      conversation_id: id,
      sender_id: me,
      sender_name: user(me).name,
      sender_avatar: user(me).avatar,
      content: content.trim(),
      created_at: new Date().toISOString(),
      deleted_at: null,
      deleted_by: null,
      attachments: attachments.map((a) => ({ ...a, message_id: nextMessageId })),
      client_message_id: null,
    };
    messages = [...messages, m];
    const c = conversations.find((x) => x.id === id);
    if (c) c.updated_at = m.created_at;
    return m;
  },

  /**
   * 메시지 삭제 (2-2) — **소프트 삭제**다. 행을 지우지 않고 표식만 남기고 본문을 비운다.
   * 서버도 삭제된 메시지의 `content` 를 빈 값으로 내려보낸다(삭제 후에도 본문이 흘러가지 않게).
   * **신고 스냅샷은 영향받지 않는다** (§11-3).
   */
  async deleteMessage(messageId: number, me: number): Promise<Message> {
    await delay(160);
    const m = messages.find((x) => x.id === messageId);
    if (!m) throw new Error('not_found');
    m.deleted_at = new Date().toISOString();
    m.deleted_by = me;
    m.content = '';
    m.attachments = [];
    return m;
  },

  /** 그룹 제목·아바타 변경 (2-3) — 방장만, 보낸 필드만. 서버는 `PATCH /chat/conversations/{id}`. */
  async updateConversation(id: number, patch: ConversationUpdatePatch): Promise<void> {
    await delay(200);
    const c = conversations.find((x) => x.id === id);
    if (!c) throw new Error('not_found');
    if (patch.title !== undefined) c.title = patch.title.trim();
    if (patch.avatar !== undefined) c.avatar = patch.avatar;
  },

  /** 대화별 알림·고정·숨김 (2-6) — 보낸 필드만 바꾼다. */
  async updateSettings(id: number, patch: ConversationSettingsPatch): Promise<MyConversationSettings> {
    await delay(160);
    const c = conversations.find((x) => x.id === id);
    if (!c) throw new Error('not_found');
    c.settings = { ...c.settings, ...patch };
    return c.settings;
  },

  /**
   * 메시지 검색 (2-7) — **내가 참여한 대화만** 훑는다.
   * 열람 범위(`history_visibility`)도 서버가 함께 적용한다 — 검색이 그 정책의 뒷문이 되면 안 된다.
   */
  async searchMessages(me: number, q: string, conversationId: number | null): Promise<MessageSearchHit[]> {
    await delay(220);
    const needle = q.trim().toLowerCase();
    if (!needle) return [];
    const mine = conversations.filter((c) => c.participants.some((p) => p.user_id === me));
    return messages
      .filter((m) => {
        if (m.deleted_at) return false;
        if (conversationId != null && m.conversation_id !== conversationId) return false;
        const c = mine.find((x) => x.id === m.conversation_id);
        if (!c) return false;
        const joined = c.participants.find((p) => p.user_id === me)?.joined_at ?? c.created_at;
        if (!isWithinHistory(m, c.history_visibility, joined)) return false;
        return m.content.toLowerCase().includes(needle);
      })
      .sort((a, b) => b.id - a.id)
      .map((m) => {
        const c = mine.find((x) => x.id === m.conversation_id)!;
        return {
          message: m,
          conversation_id: c.id,
          conversation_title:
            c.title || c.participants.find((p) => p.user_id !== me)?.name || '',
        };
      });
  },
};



// ── 초대 링크 · 공개 채널 (§11-5) ─────────────────────────────────────────────

interface MockInvite {
  conversation_id: number;
  code: string;
  expires_at: string;
  max_uses: number | null;
  used_count: number;
  revoked_at: string | null;
  created_at: string;
}

let invites: MockInvite[] = [];

/** CSPRNG 22자(base64url 128bit) 를 흉내 낸다 — 목업이라 추측 가능성은 문제가 아니다. */
function inviteCode(): string {
  const alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';
  return Array.from({ length: 22 }, () => alphabet[Math.floor(Math.random() * alphabet.length)]).join('');
}

// 공개 채널 시드 — 디렉터리에서 찾아 들어올 수 있는 대화다.
conversations = [
  ...conversations,
  conv({
    id: 20,
    kind: 'channel',
    title: '온돌 공지',
    slug: 'ondol-notice',
    visibility: 'public',
    read_only: true,
    created_at: minutesAgo(50000),
    updated_at: minutesAgo(2000),
    participants: [participant(user(2), 'owner', 50000)],
  }),
  conv({
    id: 21,
    kind: 'channel',
    title: '개발 잡담',
    slug: 'dev-talk',
    visibility: 'public',
    created_at: minutesAgo(40000),
    updated_at: minutesAgo(600),
    participants: [participant(user(3), 'owner', 40000), participant(user(5), 'member', 30000)],
  }),
  // 정원·비밀방 시연용(§16-3-A) — 비밀번호는 아래 mockPasswords.set 참고("letmein").
  conv({
    id: 22,
    kind: 'channel',
    title: '작은 독서모임',
    slug: 'small-book-club',
    visibility: 'public',
    created_at: minutesAgo(20000),
    updated_at: minutesAgo(1000),
    max_members: 3,
    locked: true,
    participants: [participant(user(4), 'owner', 20000), participant(user(6), 'member', 15000)],
  }),
];

/** 방 비밀번호 — 실서버는 해시로 저장하니 `Conversation` 에 안 둔다(D-165 와 같은 이유로
 *  목업도 따로 둔다). id → 원문(목업 전용, 비교만 하면 된다). */
const mockPasswords = new Map<number, string>([[22, 'letmein']]);

export const mockChannels = {
  /** 공개 채널 디렉터리 — 참여 여부를 함께 준다(화면이 "참여"와 "열기"를 가른다).
   *  정렬은 서버와 같은 기본(인기순=참여자 수, 동률은 최신순 타이브레이크) — `sort=recent` 는
   *  생성 시각만 본다. */
  async list(me: number, q: string, sort: ChannelSort): Promise<ChannelCard[]> {
    await delay(200);
    const needle = q.trim().toLowerCase();
    const rows = conversations
      .filter((c) => c.kind === 'channel' && c.visibility === 'public')
      .filter((c) => !needle || c.title.toLowerCase().includes(needle) || (c.slug ?? '').includes(needle))
      .map((c) => ({
        id: c.id,
        slug: c.slug ?? '',
        title: c.title,
        avatar: c.avatar,
        participant_count: c.participants.length,
        read_only: c.read_only,
        joined: c.participants.some((p) => p.user_id === me),
        max_members: c.max_members,
        locked: c.locked,
        created_at: c.created_at,
      }));
    return rows.sort((a, b) => {
      if (sort === 'popular' && a.participant_count !== b.participant_count) {
        return b.participant_count - a.participant_count;
      }
      return b.created_at.localeCompare(a.created_at);
    });
  },

  /** 공개 채널 참여 (§16-3-A) — 정원·비밀번호를 본다. `canAdmitParticipant` 가 서버와 같은 공식. */
  async join(id: number, me: number, password?: string): Promise<void> {
    await delay(220);
    const c = conversations.find((x) => x.id === id);
    if (!c) throw new Error('not_found');
    if (c.participants.some((p) => p.user_id === me)) return; // 이미 참여 중 — 멱등
    if (c.locked) {
      const supplied = password?.trim();
      if (!supplied) throw new Error('password_required');
      // 목업은 진짜 비밀번호를 안 든다 — 방 만들 때 넣은 값과 그대로 비교(해시가 아니다).
      if (supplied !== mockPasswords.get(id)) throw new Error('wrong_password');
    }
    if (!canAdmitParticipant('channel', c.participants.length, c.max_members)) {
      throw new Error('too_many_participants');
    }
    c.participants = [...c.participants, joinedNow(me, new Date().toISOString())];
  },

  /** 방 만들기 (§16-3-A) — 항상 공개 채널로, 주소는 화면이 안 받고 여기서 임의로 만든다. */
  async create(me: number, title: string, maxMembers: number | null, password: string | null): Promise<number> {
    await delay(240);
    const trimmed = title.trim();
    if (!trimmed) throw new Error('title_required');
    if (maxMembers != null && maxMembers < 2) throw new Error('capacity_too_low');
    if (maxMembers != null && maxMembers > 100) throw new Error('capacity_too_high');
    const pw = password?.trim() || null;
    if (pw != null && pw.length < 4) throw new Error('password_too_short');
    if (pw != null && pw.length > 64) throw new Error('password_too_long');

    const now = new Date().toISOString();
    const id = ++nextConversationId;
    const created = conv({
      id,
      kind: 'channel',
      title: trimmed,
      visibility: 'public',
      slug: generateRoomSlug(),
      created_at: now,
      updated_at: now,
      max_members: maxMembers,
      locked: pw != null,
      participants: [
        { user_id: me, name: user(me).name, avatar: user(me).avatar, role: 'owner', joined_at: now },
      ],
    });
    conversations = [created, ...conversations];
    if (pw != null) mockPasswords.set(id, pw);
    return id;
  },
};

export const mockInvites = {
  async list(conversationId: number): Promise<Invite[]> {
    await delay(160);
    return invites
      .filter((i) => i.conversation_id === conversationId)
      .map((i) => ({ ...i, url: `ondolchat://invite/${i.code}` }));
  },

  /** 만료는 **필수**다 — 무기한 링크는 유출 시 회수 수단이 폐기밖에 없다 (§11-5). */
  async create(conversationId: number, ttlDays: number, maxUses: number | null): Promise<Invite> {
    await delay(240);
    const row: MockInvite = {
      conversation_id: conversationId,
      code: inviteCode(),
      expires_at: new Date(Date.now() + ttlDays * 86_400_000).toISOString(),
      max_uses: maxUses,
      used_count: 0,
      revoked_at: null,
      created_at: new Date().toISOString(),
    };
    invites = [...invites, row];
    return { ...row, url: `ondolchat://invite/${row.code}` };
  },

  /**
   * 폐기. **대화 안에서만** 찾는다 — 서버와 같은 규칙이다(코드만으로 지우면 남의 대화
   * 링크를 코드 추측으로 없앨 수 있다). 없는 코드도 오류가 아니다(멱등).
   *
   * 이미 폐기된 것은 시각을 덮지 않는다 — 언제 닫혔는지가 두 번째 요청 때문에 바뀌면
   * 그 사이에 들어온 사람을 설명할 수 없게 된다.
   */
  async revoke(conversationId: number, code: string): Promise<void> {
    await delay(160);
    const row = invites.find((i) => i.conversation_id === conversationId && i.code === code);
    if (row && !row.revoked_at) row.revoked_at = new Date().toISOString();
  },

  /**
   * 미리보기 — **로그인 없이도 조회 가능하되 내용은 주지 않는다.**
   * 대화명·인원수까지가 한계다(링크를 주운 사람에게 대화를 보여주면 안 된다).
   */
  async preview(code: string): Promise<InvitePreview> {
    await delay(200);
    const row = invites.find((i) => i.code === code);
    if (!row) throw new Error('not_found');
    const c = conversations.find((x) => x.id === row.conversation_id);
    if (!c) throw new Error('not_found');
    return {
      code,
      conversation_title: c.title,
      conversation_kind: c.kind,
      participant_count: c.participants.length,
      expires_at: row.expires_at,
      usable: inviteUsable(row, new Date()),
    };
  },

  /** 참여 — **차단이 링크보다 세다** (`canAcceptInvite`). */
  async accept(code: string, me: number): Promise<number> {
    await delay(260);
    const row = invites.find((i) => i.code === code);
    if (!row) throw new Error('not_found');
    const c = conversations.find((x) => x.id === row.conversation_id);
    if (!c) throw new Error('not_found');
    const blockedByOwner = blocks.includes(c.participants.find((p) => p.role === 'owner')?.user_id ?? -1);
    if (!canAcceptInvite(row, new Date(), blockedByOwner)) throw new Error('invite_unusable');
    if (!c.participants.some((p) => p.user_id === me)) {
      c.participants = [...c.participants, joinedNow(me, new Date().toISOString())];
      row.used_count += 1;
    }
    return c.id;
  },
};
