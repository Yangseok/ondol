/**
 * 백엔드 채팅 API 응답 계약 (D-169).
 *
 * `crates/ondol-core/src/handlers/api/public/chat.rs` 의 DTO 와 **필드 이름·형태가 같아야 한다**.
 * 지금은 목업이 이 타입을 만들어 내지만, 서버를 붙이는 날 바뀌는 것은 `src/data/` 한 겹뿐이고
 * 화면은 그대로다 — 그래서 목업 단계에서도 서버 계약을 그대로 쓴다.
 *
 * 서버 명세: `/api/openapi.json`, 사람이 읽는 문서: `/developer/docs`
 */

/** 'direct' = 1:1(참여자 2명) · 'group' = 그룹(방장 + 멤버) */
export type ConversationKind = 'direct' | 'group';
export type Role = 'owner' | 'member';

export interface Participant {
  user_id: number;
  name: string;
  role: Role;
  joined_at: string;
}

export interface Message {
  id: number;
  conversation_id: number;
  /** 탈퇴 회원의 메시지는 작성자가 비어 있다(본문은 남는다). */
  sender_id: number | null;
  sender_name: string;
  content: string;
  created_at: string;
}

export interface Conversation {
  id: number;
  kind: ConversationKind;
  /** 그룹명. direct 는 빈 문자열이라 상대 이름으로 대신 그린다. */
  title: string;
  created_at: string;
  /** 마지막 메시지 시각(없으면 생성 시각) — 목록 정렬 기준 */
  updated_at: string;
}

/** GET /chat/conversations 의 한 줄 */
export interface ConversationCard extends Conversation {
  participants: Participant[];
  last_message: Message | null;
  unread: number;
  my_role: Role;
}

/** GET /chat/conversations/{id} */
export interface ConversationDetail extends Conversation {
  participants: Participant[];
  my_role: Role;
  unread: number;
}

/** POST /chat/conversations — created=false 면 기존 direct 대화를 재사용한 것 */
export interface CreatedConversation extends ConversationDetail {
  created: boolean;
}

export interface MessagePage {
  data: Message[];
  page: { limit: number; next_before: number | null };
}

export interface UserSummary {
  id: number;
  name: string;
}

export interface RemovalResult {
  removed: number;
  /** true = 스스로 나감, false = 방장이 내보냄 */
  left: boolean;
  new_owner: number | null;
  conversation_deleted: boolean;
}

/** 실시간 이벤트 (`/api/v1/chat/ws`) — 서버의 `realtime::ChatEvent` 와 같은 태그 형식. */
export type ChatEvent =
  | { type: 'message'; conversation_id: number; id: number; sender_id: number | null; sender_name: string; content: string; created_at: string }
  | { type: 'read'; conversation_id: number; user_id: number; up_to_message_id: number }
  | { type: 'typing'; conversation_id: number; user_id: number }
  | { type: 'participant'; conversation_id: number; action: 'joined' | 'left'; user_id: number };

/** 서버 오류 봉투 — `{ "error": { "code", "message" } }` */
export interface ApiError {
  error: { code: string; message: string };
}
