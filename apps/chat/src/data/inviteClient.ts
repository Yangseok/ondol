/**
 * 초대 링크 · 공개 채널 경계 (§11-5) — `chatClient` 와 같은 규약.
 *
 * 둘을 한 파일에 두는 이유: **모으는 방법**이라는 같은 문제의 두 답이다.
 * 초대 링크는 아이디를 모르는 사람을 앱 밖(문자·메일)에서 데려오고,
 * 공개 채널은 찾아오게 둔다. 지금은 방장이 회원을 검색해 초대하는 길밖에 없어,
 * 상대의 아이디를 모르면 모을 방법이 없다.
 *
 * 연결(M9): `POST/DELETE /chat/conversations/{id}/invites` · `GET/POST /chat/invites/{code}` ·
 * `GET /chat/channels` · `POST /chat/conversations/{id}/join`
 */
import type { ChannelCard, Invite, InvitePreview } from '../api/types';
import { ME, mockChannels, mockInvites } from './mockDb';
import { apiFetch } from './httpClient';
import { IS_MOCK } from '../config';

export interface InviteClient {
  /** 대화의 초대 링크 목록 (방장) */
  list(conversationId: number): Promise<Invite[]>;
  /** 만료는 **필수** — 무기한 링크는 유출 시 회수 수단이 폐기밖에 없다 */
  create(conversationId: number, ttlDays: number, maxUses: number | null): Promise<Invite>;
  /**
   * 폐기. **대화 id 가 함께 간다** — 서버 경로가 `DELETE /chat/conversations/{id}/invites/{code}`
   * 이기 때문이다. 코드만으로 폐기되면 남의 대화 링크를 코드 추측으로 없앨 수 있다.
   */
  revoke(conversationId: number, code: string): Promise<void>;
  /** 로그인 없이도 조회 가능하되 **내용은 주지 않는다** */
  preview(code: string): Promise<InvitePreview>;
  /** 참여 — 성공 시 들어간 대화 id */
  accept(code: string): Promise<number>;
}

export interface ChannelClient {
  list(q: string): Promise<ChannelCard[]>;
  join(id: number): Promise<void>;
}

const mockInviteClient: InviteClient = {
  list: (conversationId) => mockInvites.list(conversationId),
  create: (conversationId, ttlDays, maxUses) => mockInvites.create(conversationId, ttlDays, maxUses),
  revoke: (conversationId, code) => mockInvites.revoke(conversationId, code),
  preview: (code) => mockInvites.preview(code),
  accept: (code) => mockInvites.accept(code, ME.id),
};

const mockChannelClient: ChannelClient = {
  list: (q) => mockChannels.list(ME.id, q),
  join: (id) => mockChannels.join(id, ME.id),
};

const realInviteClient: InviteClient = {
  async list(conversationId) {
    return (await apiFetch<{ data: Invite[] }>(`/chat/conversations/${conversationId}/invites`)).data;
  },
  async create(conversationId, ttlDays, maxUses) {
    return (
      await apiFetch<{ data: Invite }>(`/chat/conversations/${conversationId}/invites`, {
        method: 'POST',
        body: { ttl_days: ttlDays, max_uses: maxUses },
      })
    ).data;
  },
  async revoke(conversationId, code) {
    await apiFetch(`/chat/conversations/${conversationId}/invites/${code}`, { method: 'DELETE' });
  },
  async preview(code) {
    return (await apiFetch<{ data: InvitePreview }>(`/chat/invites/${code}`)).data;
  },
  async accept(code) {
    return (
      await apiFetch<{ data: { conversation_id: number } }>(`/chat/invites/${code}/accept`, {
        method: 'POST',
      })
    ).data.conversation_id;
  },
};

const realChannelClient: ChannelClient = {
  async list(q) {
    const { data } = await apiFetch<{ data: ChannelCard[] }>(`/chat/channels?q=${encodeURIComponent(q)}`);
    // `chat_conversations` 에 avatar 컬럼이 없다(D-206 잔여) — chatClient 의 normalizeConversation
    // 과 같은 이유로 빈 문자열을 채운다(이름 첫 글자 대체 표시로 충분한 자리).
    return data.map((c) => ({ ...c, avatar: '' }));
  },
  async join(id) {
    await apiFetch(`/chat/conversations/${id}/join`, { method: 'POST' });
  },
};

export const inviteClient: InviteClient = IS_MOCK ? mockInviteClient : realInviteClient;
export const channelClient: ChannelClient = IS_MOCK ? mockChannelClient : realChannelClient;
