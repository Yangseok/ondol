/**
 * 데이터 접근 한 겹 (D-170) — 화면과 서버 사이의 **유일한 경계**.
 *
 * 반환 타입은 서버 계약(`src/api/types.ts`) 그대로다 — 목업이든 실서버든 화면·훅은
 * 이 파일 하나만 보고, 어느 쪽을 쓸지는 `config.IS_MOCK`(.env `EXPO_PUBLIC_MOCK`) 하나가 정한다.
 */
import { mockDb, mockPolicy, mockRoom, ME } from './mockDb';
import { apiFetch, apiUpload } from './httpClient';
import { IS_MOCK } from '../config';
import type {
  Attachment,
  ChatPolicy,
  Conversation,
  ConversationSettingsPatch,
  ConversationUpdatePatch,
  ConversationCard,
  ConversationDetail,
  CreatedConversation,
  Message,
  MessageSearchHit,
  MyConversationSettings,
  RemovalResult,
  UserSummary,
} from '../api/types';

export interface ChatClient {
  /**
   * 사이트 전역 채팅 정책 (§11-6) — `GET /chat/policy`.
   *
   * 대화 응답에 섞지 않는다: 같은 값이 대화 수만큼 실려 오고, 관리자가 바꿨을 때
   * 무엇을 무효화해야 하는지도 흐려진다. 한 벌만 받아 오래 캐시한다.
   */
  policy(): Promise<ChatPolicy>;
  listConversations(): Promise<ConversationCard[]>;
  conversation(id: number): Promise<ConversationDetail>;
  /** 최신순. `before` 보다 작은 id 를 `limit` 건 — 서버의 커서 페이지네이션과 동일. */
  messages(id: number, before: number | null, limit: number): Promise<Message[]>;
  /**
   * `clientMessageId` 는 오프라인 전송 큐(§11-4 2-8)의 멱등키 — 재시도는 **같은 값**을
   * 다시 실어 보내야 한다(`generateClientMessageId()`는 보내는 쪽이 최초 1회만 부른다).
   * 서버가 `UNIQUE(conversation_id, client_message_id)`로 중복을 걸러 기존 메시지를
   * 그대로 돌려준다(D-148 선점) — 실제로는 도착했는데 응답만 유실된 재시도도 안전하다.
   */
  send(id: number, content: string, clientMessageId: string): Promise<Message>;
  markRead(id: number, upToMessageId: number): Promise<number | null>;
  unreadTotal(): Promise<number>;
  searchUsers(q: string): Promise<UserSummary[]>;
  createConversation(
    kind: 'direct' | 'group',
    title: string,
    participantIds: number[],
  ): Promise<CreatedConversation>;
  invite(id: number, userIds: number[]): Promise<number[]>;
  removeParticipant(id: number, userId: number): Promise<RemovalResult>;

  // ── §11-4 ──
  /**
   * 첨부 업로드 — 메시지 전송과 **분리된 단계**다(2-1).
   * 전송이 실패해 재시도할 때 파일을 다시 올리지 않기 위한 분리다.
   *
   * `conversationId` 가 필요하다 — 서버 경로가 `/chat/conversations/{id}/attachments`
   * 이기 때문이다(참여자만 올릴 수 있게 하는 근거, D-209 에서 목업에 없던 이 인자를 채웠다).
   *
   * `purpose` 는 서버 저장 폴더 힌트다(D-212) — 그룹 아바타 변경(2-3)이 이 업로드를
   * 재사용하므로 `'avatar'`를 넘겨 `uploads/chat/avatar/`에, 보통 메시지 첨부는
   * 생략하면 `uploads/chat/attach/`에 쌓인다.
   */
  uploadAttachment(
    conversationId: number,
    uri: string,
    mime: string,
    size: number,
    purpose?: 'avatar',
  ): Promise<Attachment>;
  sendWithAttachments(id: number, content: string, attachments: Attachment[]): Promise<Message>;
  /** 소프트 삭제 — 본인 또는 방장 (2-2) */
  deleteMessage(messageId: number): Promise<Message>;
  /** 제목·아바타 변경 — 방장만, 보낸 필드만 바뀐다 (2-3). 아바타는 첨부(2-1) 업로드를 먼저
   *  거쳐 얻은 URL 을 넣는다 — 이 메서드 자체는 파일을 받지 않는다. */
  updateConversation(id: number, patch: ConversationUpdatePatch): Promise<void>;
  /** 메시지 검색 — 내가 참여한 대화만 (2-7) */
  searchMessages(q: string, conversationId: number | null): Promise<MessageSearchHit[]>;
  /** 대화별 알림·고정·숨김 (2-6) — 보낸 필드만 바뀐다 */
  updateSettings(id: number, patch: ConversationSettingsPatch): Promise<MyConversationSettings>;
}

/** 목업 구현 — 로그인한 사람은 항상 `ME` 다. */
const mockClient: ChatClient = {
  policy: async () => mockPolicy,
  listConversations: () => mockDb.listConversations(ME.id),
  conversation: (id) => mockDb.conversation(id, ME.id),
  messages: (id, before, limit) => mockDb.messages(id, before, limit),
  send: (id, content, clientMessageId) => mockDb.send(id, ME.id, content, clientMessageId),
  markRead: (id, upTo) => mockDb.markRead(id, ME.id, upTo),
  unreadTotal: () => mockDb.unreadTotal(ME.id),
  searchUsers: (q) => mockDb.searchUsers(q, ME.id),
  createConversation: (kind, title, ids) => mockDb.createConversation(ME.id, kind, title, ids),
  invite: (id, userIds) => mockDb.invite(id, userIds),
  removeParticipant: (id, userId) => mockDb.removeParticipant(id, userId, ME.id),
  uploadAttachment: (_conversationId, uri, mime, size, _purpose) => mockRoom.uploadAttachment(uri, mime, size),
  sendWithAttachments: (id, content, attachments) =>
    mockRoom.sendWithAttachments(id, ME.id, content, attachments),
  deleteMessage: (messageId) => mockRoom.deleteMessage(messageId, ME.id),
  updateConversation: (id, patch) => mockRoom.updateConversation(id, patch),
  searchMessages: (q, conversationId) => mockRoom.searchMessages(ME.id, q, conversationId),
  updateSettings: (id, patch) => mockRoom.updateSettings(id, patch),
};

/**
 * `avatar` 결손 보정 — 스키마에 없던 시절의 잔여 호환용 자리(D-209). D-210 부터 서버가
 * 실어 보내므로 지금은 사실상 no-op 이지만, 다음에 또 이런 잔여 필드가 생기면 채울 자리라
 * 함수는 남겨 둔다.
 */
function normalizeConversation<T extends Partial<Conversation>>(raw: T): T & Conversation {
  return {
    avatar: '',
    ...raw,
  } as T & Conversation;
}

interface Envelope<T> {
  data: T;
}
interface PagedEnvelope<T> {
  data: T[];
  page: { next_before?: number | null };
}

async function sendMessage(
  id: number,
  content: string,
  attachmentIds: number[],
  clientMessageId?: string,
): Promise<Message> {
  const res = await apiFetch<Envelope<Message>>(`/chat/conversations/${id}/messages`, {
    method: 'POST',
    body: { content, attachment_ids: attachmentIds, client_message_id: clientMessageId },
  });
  return res.data;
}

const realClient: ChatClient = {
  async policy() {
    return (await apiFetch<Envelope<ChatPolicy>>('/chat/policy')).data;
  },
  async listConversations() {
    const { data } = await apiFetch<PagedEnvelope<ConversationCard>>('/chat/conversations');
    return data.map(normalizeConversation);
  },
  async conversation(id) {
    const { data } = await apiFetch<Envelope<ConversationDetail>>(`/chat/conversations/${id}`);
    return normalizeConversation(data);
  },
  async messages(id, before, limit) {
    const qs = new URLSearchParams({ limit: String(limit) });
    if (before != null) qs.set('before', String(before));
    const { data } = await apiFetch<PagedEnvelope<Message>>(`/chat/conversations/${id}/messages?${qs}`);
    return data;
  },
  send: (id, content, clientMessageId) => sendMessage(id, content, [], clientMessageId),
  async markRead(id, upToMessageId) {
    const { data } = await apiFetch<Envelope<{ last_read_message_id: number | null }>>(
      `/chat/conversations/${id}/read`,
      { method: 'POST', body: { up_to_message_id: upToMessageId } },
    );
    return data.last_read_message_id;
  },
  async unreadTotal() {
    return (await apiFetch<Envelope<{ unread: number }>>('/chat/unread_count')).data.unread;
  },
  async searchUsers(q) {
    const { data } = await apiFetch<Envelope<{ id: number; name: string }[]>>(
      `/users/search?q=${encodeURIComponent(q)}`,
    );
    // 서버는 검색 결과에 아바타를 싣지 않는다 — 이름 첫 글자 대체 표시로 충분한 자리다.
    return data.map((u): UserSummary => ({ ...u, avatar: '' }));
  },
  async createConversation(kind, title, participantIds) {
    const { data } = await apiFetch<Envelope<CreatedConversation>>('/chat/conversations', {
      method: 'POST',
      body: { kind, title, participant_ids: participantIds },
    });
    return normalizeConversation(data);
  },
  async invite(id, userIds) {
    const { data } = await apiFetch<Envelope<{ added: number[] }>>(
      `/chat/conversations/${id}/participants`,
      { method: 'POST', body: { user_ids: userIds } },
    );
    return data.added;
  },
  async removeParticipant(id, userId) {
    return (
      await apiFetch<Envelope<RemovalResult>>(`/chat/conversations/${id}/participants/${userId}`, {
        method: 'DELETE',
      })
    ).data;
  },
  async uploadAttachment(conversationId, uri, mime, _size, purpose) {
    const name = uri.split('/').pop() || `upload-${Date.now()}`;
    const qs = purpose ? `?purpose=${purpose}` : '';
    return (
      await apiUpload<Envelope<Attachment>>(`/chat/conversations/${conversationId}/attachments${qs}`, {
        uri,
        mime,
        name,
      })
    ).data;
  },
  sendWithAttachments: (id, content, attachments) =>
    sendMessage(id, content, attachments.map((a) => a.id)),
  async deleteMessage(messageId) {
    return (await apiFetch<Envelope<Message>>(`/chat/messages/${messageId}`, { method: 'DELETE' })).data;
  },
  async updateConversation(id, patch) {
    if (patch.title === undefined && patch.avatar === undefined) return; // 보낼 것이 없다.
    // 보낸 필드만 담는다 — `patch`에 없는 키까지 body 에 넣으면 서버가 "보냈다"로 읽는다
    // (PATCH /chat/conversations/{id} 는 D-210 부터 title/avatar 둘 다 부분 갱신이다).
    const body: { title?: string; avatar?: string } = {};
    if (patch.title !== undefined) body.title = patch.title;
    if (patch.avatar !== undefined) body.avatar = patch.avatar;
    await apiFetch(`/chat/conversations/${id}`, { method: 'PATCH', body });
  },
  async searchMessages(q, conversationId) {
    const qs = new URLSearchParams({ q });
    if (conversationId != null) qs.set('conversation_id', String(conversationId));
    return (await apiFetch<Envelope<MessageSearchHit[]>>(`/chat/search?${qs}`)).data;
  },
  async updateSettings(id, patch) {
    return (
      await apiFetch<Envelope<MyConversationSettings>>(`/chat/conversations/${id}/settings`, {
        method: 'PATCH',
        body: patch,
      })
    ).data;
  },
};

export const chatClient: ChatClient = IS_MOCK ? mockClient : realClient;
