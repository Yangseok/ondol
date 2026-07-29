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
  Conversation,
  ConversationCard,
  ConversationDetail,
  CreatedConversation,
  Message,
  MyConversationSettings,
  Participant,
  RemovalResult,
  UserSummary,
} from '../api/types';

export const ME: UserSummary = { id: 1, name: '나', avatar: '' };

interface MockUser extends UserSummary {
  username: string;
}

const USERS: MockUser[] = [
  ME as MockUser,
  { id: 2, name: '김온돌', username: 'ondol', avatar: '' },
  { id: 3, name: '이보리', username: 'bori', avatar: '' },
  { id: 4, name: '박수민', username: 'sumin', avatar: '' },
  { id: 5, name: '최지호', username: 'jiho', avatar: '' },
  { id: 6, name: '정하늘', username: 'haneul', avatar: '' },
];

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
    retention_days: null,
    cursors: {},
    settings: { muted_until: null, pinned_at: null, hidden_at: null },
    ...seed,
  };
}

const minutesAgo = (n: number) => new Date(Date.now() - n * 60_000).toISOString();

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

  async send(id: number, me: number, content: string): Promise<Message> {
    await delay(150);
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
      client_message_id: null,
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
