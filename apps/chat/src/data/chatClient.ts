/**
 * 데이터 접근 한 겹 (D-170) — 화면과 서버 사이의 **유일한 경계**.
 *
 * 지금은 목업이 응답하지만 반환 타입은 서버 계약(`src/api/types.ts`) 그대로다.
 * 서버를 붙일 때 바뀌는 것은 이 파일의 구현 하나이고, 화면·훅은 손대지 않는다.
 *
 * 실제 연결 시 할 일:
 *   1. `httpClient` 를 만들어 `fetch(`${API_BASE}/api/v1/chat/...`)` 로 채운다
 *   2. `Authorization: Bearer <access_token>` 헤더 (expo-secure-store 의 토큰)
 *   3. `chatClient` 가 목업 대신 그것을 내보내게 한다
 */
import { mockDb, mockPolicy, mockRoom, ME } from './mockDb';
import type {
  Attachment,
  ChatPolicy,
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
  send(id: number, content: string): Promise<Message>;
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
   */
  uploadAttachment(uri: string, mime: string, size: number): Promise<Attachment>;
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
  send: (id, content) => mockDb.send(id, ME.id, content),
  markRead: (id, upTo) => mockDb.markRead(id, ME.id, upTo),
  unreadTotal: () => mockDb.unreadTotal(ME.id),
  searchUsers: (q) => mockDb.searchUsers(q, ME.id),
  createConversation: (kind, title, ids) => mockDb.createConversation(ME.id, kind, title, ids),
  invite: (id, userIds) => mockDb.invite(id, userIds),
  removeParticipant: (id, userId) => mockDb.removeParticipant(id, userId, ME.id),
  uploadAttachment: (uri, mime, size) => mockRoom.uploadAttachment(uri, mime, size),
  sendWithAttachments: (id, content, attachments) =>
    mockRoom.sendWithAttachments(id, ME.id, content, attachments),
  deleteMessage: (messageId) => mockRoom.deleteMessage(messageId, ME.id),
  updateConversation: (id, patch) => mockRoom.updateConversation(id, patch),
  searchMessages: (q, conversationId) => mockRoom.searchMessages(ME.id, q, conversationId),
  updateSettings: (id, patch) => mockRoom.updateSettings(id, patch),
};

export const chatClient: ChatClient = mockClient;

/** 화면이 "나"를 알아야 하는 곳(내 말풍선 정렬 등)에서 쓴다. 서버 연결 시 세션 사용자로 대체. */
export const currentUser = ME;

/** 지금 어느 구현이 물려 있는지 알리는 **코드용 표식** — 화면에는 노출하지 않는다 (D-170 번복).
    `httpClient` 로 갈아끼울 때 여기를 false 로 바꾸면 전환 여부가 한 눈에 드러난다. */
export const IS_MOCK = true;
