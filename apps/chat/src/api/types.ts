/**
 * 백엔드 채팅 API 응답 계약 (D-169 · Phase 2 는 D-171 §11).
 *
 * `crates/ondol-core/src/handlers/api/public/chat.rs` 의 DTO 와 **필드 이름·형태가 같아야 한다**.
 * 지금은 목업이 이 타입을 만들어 내지만, 서버를 붙이는 날 바뀌는 것은 `src/data/` 한 겹뿐이고
 * 화면은 그대로다 — 그래서 목업 단계에서도 서버 계약을 그대로 쓴다.
 *
 * **화면은 이 파일 밖의 타입을 만들지 않는다** (§11-0 드리프트 방어 2): 목업 전용 필드가 하나라도
 * 생기면 화면이 "서버에 없는 동작"에 기대기 시작하고, 그때는 연결이 아니라 재작성이 된다.
 * Phase 2 DTO 는 서버가 아직 없으므로 **이 파일이 먼저 계약을 확정한다** — M8 이 여기에 맞춘다.
 *
 * 서버 명세: `/api/openapi.json`, 사람이 읽는 문서: `/developer/docs`
 */

// ── 대화 ──────────────────────────────────────────────────────────────────────

/** 'direct' = 1:1(참여자 2명) · 'group' = 그룹(방장 + 멤버) · 'channel' = 공개 채널(§11-5) */
export type ConversationKind = 'direct' | 'group' | 'channel';
export type Role = 'owner' | 'member';

/** 공개 채널만 'public' — 검색·참여가 열린다. 나머지는 초대/링크로만 들어온다. */
export type Visibility = 'private' | 'public';

/**
 * 가입 이전 대화를 볼 수 있는가 (§11-4 2-11).
 * 기본: direct·group = 'all', channel = 'since_join'.
 */
export type HistoryVisibility = 'all' | 'since_join';

/**
 * 보존 기간이 지난 메시지를 어떻게 지우는가 (§11-6).
 * `hard` 는 행을 없애고, `anonymize` 는 본문만 비우고 시각·발신자를 남긴다.
 */
export type RetentionMode = 'hard' | 'anonymize';

/**
 * `GET /chat/policy` — 사이트 전역 채팅 정책 (`site_settings` 유래).
 *
 * 대화마다 오지 않고 **한 번만** 온다. 전역 설정이 대화 응답에 섞여 오면 같은 값이 N벌
 * 실려 오고, 관리자가 바꿨을 때 무엇을 무효화해야 하는지도 흐려진다.
 */
export interface ChatPolicy {
  /** 0 = 무제한 (뼈대 기본은 아무것도 지우지 않는다) */
  retention_days: number;
  /** 문구가 이 값에 따라 갈린다 — `anonymize` 인데 "삭제"라고 적으면 거짓말이 된다 (D-157) */
  retention_mode: RetentionMode;
}

export interface Participant {
  user_id: number;
  name: string;
  /** 프로필 이미지 경로. 없으면 빈 문자열 — 화면은 이름 첫 글자로 대신 그린다. */
  avatar: string;
  role: Role;
  joined_at: string;
}

// ── 첨부 (§11-4 2-1) ──────────────────────────────────────────────────────────

export interface Attachment {
  id: number;
  message_id: number | null;
  path: string;
  mime: string;
  size: number;
  /** 이미지가 아니면 null */
  width: number | null;
  height: number | null;
  thumb_path: string | null;
}

// ── 메시지 ────────────────────────────────────────────────────────────────────

export interface Message {
  id: number;
  conversation_id: number;
  /** 탈퇴 회원의 메시지는 작성자가 비어 있다(본문은 남는다). */
  sender_id: number | null;
  sender_name: string;
  sender_avatar: string;
  content: string;
  created_at: string;
  /**
   * 소프트 삭제 (§11-4 2-2) — 값이 있으면 본문 대신 "삭제된 메시지입니다"를 그린다.
   * 서버는 삭제된 메시지의 `content` 를 비워 보낸다(삭제 후에도 본문이 흘러가지 않게).
   */
  deleted_at: string | null;
  deleted_by: number | null;
  attachments: Attachment[];
  /** 오프라인 큐 멱등키 (§11-4 2-8) — 재시도해도 같은 메시지가 두 번 남지 않는다. */
  client_message_id: string | null;
}

export interface Conversation {
  id: number;
  kind: ConversationKind;
  /** 그룹·채널명. direct 는 빈 문자열이라 상대 이름으로 대신 그린다. */
  title: string;
  avatar: string;
  created_at: string;
  /** 마지막 메시지 시각(없으면 생성 시각) — 목록 정렬 기준 */
  updated_at: string;
  visibility: Visibility;
  /** 공개 채널 주소. 그 외에는 null */
  slug: string | null;
  /** 공지형 — 방장만 쓴다 (§11-5) */
  read_only: boolean;
  history_visibility: HistoryVisibility;
  /** 방 정원(§16-3-A) — 채널에서만 값을 갖는다. null = 전역 기본(100명). */
  max_members: number | null;
  /** 비밀번호가 걸려 있는가 — 해시는 절대 오지 않는다, 이 불리언만. */
  locked: boolean;
}

/**
 * PATCH /chat/conversations/{id} — 보낸 필드만 바뀐다. 방장만(그룹·채널 대표 정보라
 * `ConversationSettingsPatch`처럼 사람마다 다른 값이 아니다 — 그래서 별도 타입이다).
 * `max_members`/`password`는 채널 전용(§16-3-A) — `null`은 "해제"(무제한/자유 입장).
 */
export interface ConversationUpdatePatch {
  title?: string;
  avatar?: string;
  max_members?: number | null;
  password?: string | null;
}

/** PATCH /chat/conversations/{id}/settings — 보낸 필드만 바뀐다 */
export interface ConversationSettingsPatch {
  muted_until?: string | null;
  pinned_at?: string | null;
  hidden_at?: string | null;
}

/** 나에게만 해당하는 대화 설정 (§11-4 2-6) — 참여자 행에 저장되므로 사람마다 다르다. */
export interface MyConversationSettings {
  /** 이 시각까지 알림을 받지 않는다. null = 알림 켬 */
  muted_until: string | null;
  /** 목록 상단 고정 시각. null = 고정 아님 */
  pinned_at: string | null;
  /** 숨김 시각. 새 메시지가 오면 서버가 비운다(숨김은 나가기와 다르다) */
  hidden_at: string | null;
}

/** GET /chat/conversations 의 한 줄 */
export interface ConversationCard extends Conversation {
  participants: Participant[];
  last_message: Message | null;
  unread: number;
  my_role: Role;
  my_settings: MyConversationSettings;
}

/** GET /chat/conversations/{id} */
export interface ConversationDetail extends Conversation {
  participants: Participant[];
  my_role: Role;
  unread: number;
  my_settings: MyConversationSettings;
  /** 내가 이 대화에 들어온 시각 — `history_visibility='since_join'` 의 기준점 */
  my_joined_at: string;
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
  avatar: string;
}

export interface RemovalResult {
  removed: number;
  /** true = 스스로 나감, false = 방장이 내보냄 */
  left: boolean;
  new_owner: number | null;
  conversation_deleted: boolean;
}

// ── 친구 (§11-2) ──────────────────────────────────────────────────────────────

export type FriendStatus = 'pending' | 'accepted' | 'rejected';

/**
 * 관계는 **행 하나**다(양방향 미러링 아님) — 방향은 `requester_id` 가 갖는다.
 * 화면이 "내가 보낸 요청"과 "받은 요청"을 구분해야 하므로 방향 정보는 버릴 수 없다.
 */
export interface Friend {
  user: UserSummary;
  status: FriendStatus;
  /** true = 내가 보낸 요청, false = 상대가 보낸 요청 */
  outgoing: boolean;
  created_at: string;
  responded_at: string | null;
}

/** GET /chat/friends 의 `status` 질의값 */
export type FriendListFilter = 'accepted' | 'incoming' | 'outgoing';

// ── 신고 · 차단 (§11-3) ───────────────────────────────────────────────────────

export type ReportReason = 'spam' | 'abuse' | 'sexual' | 'illegal' | 'other';

export interface ReportInput {
  reported_user_id: number | null;
  conversation_id: number | null;
  message_id: number | null;
  reason: ReportReason;
  detail: string;
}

/** POST /chat/reports 의 응답 — 접수 사실만 돌려준다(처리 결과는 알리지 않는다). */
export interface ReportReceipt {
  id: number;
  created_at: string;
}

export interface BlockedUser {
  user: UserSummary;
  created_at: string;
}

// ── 초대 링크 · 공개 채널 (§11-5) ─────────────────────────────────────────────

export interface Invite {
  code: string;
  url: string;
  /** 무기한 링크는 만들지 않는다 — 유출 시 회수 수단이 폐기밖에 없다 */
  expires_at: string;
  /** null = 무제한 */
  max_uses: number | null;
  used_count: number;
  revoked_at: string | null;
  created_at: string;
}

/**
 * GET /chat/invites/{code} — **로그인 없이도 조회 가능하되 내용은 주지 않는다.**
 * 대화명·인원수까지가 한계다(링크를 주운 사람에게 대화를 보여주면 안 된다).
 */
export interface InvitePreview {
  code: string;
  conversation_title: string;
  conversation_kind: ConversationKind;
  participant_count: number;
  expires_at: string;
  /** 만료·폐기·상한 초과를 서버가 이미 판정해 준다 */
  usable: boolean;
}

/** GET /chat/channels — 공개 채널 디렉터리 */
export interface ChannelCard {
  id: number;
  slug: string;
  title: string;
  avatar: string;
  participant_count: number;
  read_only: boolean;
  /** 이미 참여 중이면 화면이 "열기"로 바꾼다 */
  joined: boolean;
  /** 방 정원(§16-3-A) — null = 전역 기본(100명). 목록의 "12/30" 표시. */
  max_members: number | null;
  /** 비밀번호가 걸려 있는가 — 목록의 자물쇠 표시. */
  locked: boolean;
  /** 최신순 정렬 기준(§16-3-F). */
  created_at: string;
}

/** 방 찾기 정렬 기준(§16-3-F) — 서버가 정렬한다(페이지 경계와 어긋나지 않게). */
export type ChannelSort = 'popular' | 'recent';

// ── 검색 (§11-4 2-7) ──────────────────────────────────────────────────────────

export interface MessageSearchHit {
  message: Message;
  conversation_id: number;
  conversation_title: string;
}

// ── 인증 (§11-1) ──────────────────────────────────────────────────────────────

/**
 * 캡차 챌린지 (D-091 프로바이더 선택제) — 서버 `security::captcha::CaptchaView` 의 거울.
 *
 * **앱에는 세션이 없다.** 웹은 정답을 세션에 넣어 두지만(`CAPTCHA_KEY`), 앱은 Bearer 토큰으로
 * 다니므로 챌린지를 `id` 로 묶는다 — 서버가 발급하고, 답을 보낼 때 그 id 를 함께 보낸다.
 * (§11-1 의 API 표에는 `captcha_token?` 하나만 적혀 있었다 — 그것만으로는 **무엇을 보고 답하는지**를
 *  앱에 줄 수 없어 계약을 이렇게 넓힌다. M8 이 여기 맞춘다.)
 */
export interface CaptchaChallenge {
  id: string;
  kind: 'arithmetic' | 'image' | 'turnstile';
  /** arithmetic 전용 — "3 + 4" 같은 문제 문자열 */
  question: string | null;
  /** image 전용 — 왜곡 렌더 이미지 주소 */
  image_url: string | null;
  /** turnstile 전용 — 위젯 사이트 키(공개값) */
  site_key: string | null;
}

/** POST /api/v1/auth/login 성공 응답 */
export interface AuthSession {
  access_token: string;
  refresh_token: string;
  token_type: 'Bearer';
  expires_in: number;
  scopes: string[];
  user: UserSummary;
}

/** GET /chat/../auth/devices 한 줄 (§12-2, D-172) — 등록은 로그인 요청의 `device` 필드로만 한다. */
export interface Device {
  device_id: string;
  platform: string;
  model: string;
  os_version: string;
  app_version: string;
  /** 사용자가 붙인 이름(선택) — 비어 있으면 화면이 platform/model로 대신 그린다. */
  label: string;
  first_seen_at: string;
  last_seen_at: string;
  /** 지금 이 요청에 쓰인 토큰이 속한 기기인가. */
  current: boolean;
}

/**
 * 로그인 실패 코드 — **아이디 오류와 비밀번호 오류를 구분하지 않는다**(계정 존재 여부 유출).
 * 화면은 이 코드로만 분기하고, 문구는 i18n 카탈로그에서 가져온다.
 */
export type AuthErrorCode =
  | 'invalid_credentials'
  | 'captcha_required'
  | 'too_many_attempts'
  /**
   * **이 서버는 발급하지 않는다** — 휴면 계정은 로그인이 성립하고 그 자리에서 복원된다
   * (`domain::member::evaluate_login`). 계획서 §11-1 은 "휴면은 해제 안내"를 적었지만,
   * 웹이 이미 자동 복원이므로 앱만 거부하면 정책이 둘로 갈린다(D-175 의 교훈).
   *
   * 코드를 남겨 두는 이유: 파생 사이트가 정책을 바꿀 수 있는 지점이고, 서버가 보내면
   * 앱이 문구를 갖고 있어야 한다. 지우면 그 사이트에서 알 수 없는 코드가 된다.
   */
  | 'dormant_account'
  | 'client_not_first_party'
  /** 등록은 됐지만 정지된 클라이언트 — 1st-party 여부와 **다른 원인**이다 */
  | 'client_disabled'
  /** 이 사이트에 그 제공자 자격증명이 설정되지 않았다 — 기능이 **없다**(고장이 아니다) */
  | 'provider_disabled'
  /** 제공자에 닿지 못했다(공개키 조회 실패 등) — 다시 시도하면 될 수 있다 */
  | 'provider_unavailable'
  /** 소셜 토큰을 검증하지 못했다 — 어디가 틀렸는지는 알려주지 않는다 */
  | 'invalid_social_token'
  /**
   * **확인된 같은 이메일을 쓰는 회원이 이미 있다.**
   *
   * 두 번째 계정을 조용히 만들지 않는다(사용자는 자기 글이 사라진 것처럼 느낀다)
   * — 자동 병합도 하지 않는다(남의 이메일을 쓰는 소셜 계정으로 계정을 가져갈 수 있다, D-088).
   * 웹에서 로그인한 뒤 연결하도록 안내한다.
   */
  | 'social_email_taken'
  /** 탈퇴 유예 중 — 앱은 자동 철회 대신 복구를 묻는다 (§11-4-A 선결 2) */
  | 'withdrawal_pending';

export type SocialProvider = 'apple' | 'kakao' | 'naver' | 'google';

// ── 계정 삭제 (§11-4 2-12 · 11-4-A) ───────────────────────────────────────────

/**
 * 재인증 증빙 — 소셜 전용 회원은 비밀번호를 **알 수 없다**(가입 시 무작위 UUID).
 * 그 사람에게도 삭제 수단이 있어야 한다(App Store 5.1.1(v)).
 */
export type ReauthProof =
  | { kind: 'password'; password: string }
  | { kind: 'social'; provider: SocialProvider };

/** DELETE /api/v1/auth/account 의 결과 */
export interface WithdrawalResult {
  /** 유예 없이 즉시 삭제됐으면 null */
  purge_at: string | null;
}

/** 유예 중 로그인 시 — 화면은 이 값을 보여주고 복구 여부를 **묻는다**(조용히 되살리지 않는다) */
export interface WithdrawalPending {
  purge_at: string;
}

/**
 * 탈퇴 화면이 필요로 하는 것 — **가능한 재인증 수단과 유예 정책**.
 *
 * 수단을 서버가 알려줘야 하는 이유: 소셜 전용 회원은 비밀번호를 알 수 없으므로(가입 시 무작위 UUID)
 * 비밀번호 칸만 그리면 **그 사람은 계정을 지울 수 없다** — App Store 5.1.1(v) 위반이다.
 * 유예 일수도 함께 받는다: "며칠 뒤 영구 삭제"를 **누르기 전에** 알려야 삭제인지 비활성인지가 분명하다.
 */
export interface WithdrawalOptions {
  has_password: boolean;
  social_providers: SocialProvider[];
  /** 0이면 즉시 영구 삭제, >0이면 그만큼 유예 후 삭제 (웹과 같은 정책, D-023) */
  grace_days: number;
}

// ── 실시간 ────────────────────────────────────────────────────────────────────

/** 실시간 이벤트 (`/api/v1/chat/ws`) — 서버의 `realtime::ChatEvent` 와 같은 태그 형식. */
export type ChatEvent =
  | {
      type: 'message';
      conversation_id: number;
      id: number;
      sender_id: number | null;
      sender_name: string;
      content: string;
      created_at: string;
    }
  | { type: 'read'; conversation_id: number; user_id: number; up_to_message_id: number }
  | { type: 'typing'; conversation_id: number; user_id: number }
  | { type: 'participant'; conversation_id: number; action: 'joined' | 'left'; user_id: number }
  /** §11-4 2-2 — 지워진 메시지를 열려 있는 화면에서도 즉시 접는다.
   *  필드명이 `id` 인 것에 주의: 서버 `ChatEvent::MessageDeleted` 가 그렇게 보낸다
   *  (예전엔 여기 `message_id` 로 적혀 있었는데, 쓰는 곳이 없어 드러나지 않았을 뿐 계약 위반이었다). */
  | { type: 'message_deleted'; conversation_id: number; id: number; deleted_by: number }
  /** §11-4 2-3 — 제목·아바타 변경 */
  | { type: 'conversation_updated'; conversation_id: number; title: string; avatar: string }
  /** §16-3-F — 연결 요청 도착. **대화가 아니라 나(로그인한 회원) 앞으로** 온다 —
   *  서버가 이미 나를 대상으로 걸러 보내므로 화면은 `target_user_id` 를 보지 않는다. */
  | { type: 'friend_request'; target_user_id: number; from_user_id: number; from_name: string }
  /** §16-3-F — 내가 보낸 요청이 수락됨(명시적 수락 또는 교차 요청 즉시 성립 모두 포함). */
  | { type: 'friend_accepted'; target_user_id: number; from_user_id: number; from_name: string };

/** 서버 오류 봉투 — `{ "error": { "code", "message" } }` */
export interface ApiError {
  error: { code: string; message: string };
}
