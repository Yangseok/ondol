/**
 * 앱 문구 카탈로그 (D-093 규약을 앱에도 적용) — 화면에 한국어를 직접 쓰지 않는다.
 *
 * 서버(`crates/ondol-core/i18n/*.json`)와 같은 3언어(ko/en/ja)를 갖고, 키가 빠지면
 * 타입 검사에서 걸린다(모든 카탈로그가 같은 키 집합을 갖도록 `Catalog` 로 고정).
 * 라이브러리 없이 이 정도로 충분하다 — 늘어나면 i18next 로 옮긴다.
 */
import { useSessionStore } from '../stores/session';

export type Lang = 'ko' | 'en' | 'ja';

const ko = {
  'app.name': 'Ondol Chat',
  'nav.conversations': '대화',
  'nav.new': '새 대화',
  'nav.settings': '설정',
  'nav.friends': '친구',
  /** iOS 뒤로가기 버튼 라벨 — 짧아야 잘리지 않는다. */
  'nav.back_to_list': '대화 목록',
  'nav.back_to_friends': '친구 목록',

  'login.title': 'Ondol 계정으로 시작하기',
  'login.subtitle': '대화는 로그인한 계정으로 주고받습니다.',
  'login.id_placeholder': '아이디',
  'login.password_placeholder': '비밀번호',
  'login.submit': '로그인',
  'login.remember': '자동 로그인',
  'login.signup': '회원가입',
  'login.forgot': '비밀번호 찾기',
  'login.or': '또는',
  'login.social.apple': 'Apple로 로그인',
  'login.social.kakao': '카카오로 로그인',
  'login.social.naver': '네이버로 로그인',
  'login.social.google': 'Google로 로그인',
  'login.captcha_placeholder': '정답 입력',
  'login.captcha_hint': '자동 로그인 시도를 막기 위한 확인입니다.',

  /** 아이디 오류와 비밀번호 오류를 **구분하지 않는다** — 계정 존재 여부가 새면 안 된다. */
  'login.error.invalid_credentials': '아이디 또는 비밀번호가 올바르지 않습니다.',
  'login.error.captcha_required': '아래 문제의 정답을 입력해 주세요.',
  'login.error.too_many_attempts': '시도가 너무 많습니다. 잠시 후 다시 시도해 주세요.',
  'login.error.dormant_account': '휴면 계정입니다. 웹에서 휴면 해제 후 이용해 주세요.',
  'login.error.client_not_first_party': '이 앱은 로그인 권한이 없습니다. 앱을 최신 버전으로 업데이트해 주세요.',
  'login.error.network': '연결하지 못했습니다. 네트워크를 확인해 주세요.',

  'login.validation.id_required': '아이디를 입력해 주세요.',
  'login.validation.password_required': '비밀번호를 입력해 주세요.',

  /** 유예 중 로그인 — **조용히 되살리지 않고 묻는다** (§11-4-A 선결 2). */
  'withdrawal.title': '삭제 예약된 계정입니다',
  'withdrawal.body': '{date}에 영구 삭제됩니다. 지금 복구하면 계속 사용할 수 있습니다.',
  'withdrawal.restore': '계정 복구하기',
  'withdrawal.keep': '삭제 유지',

  'list.empty_title': '아직 대화가 없습니다',
  'list.empty_body': '아래 “새 대화”에서 상대를 찾아 시작해 보세요.',
  'list.group_members': '{n}명',
  'list.no_messages': '메시지가 없습니다',
  'list.loading': '불러오는 중…',

  'new.search_placeholder': '닉네임 또는 아이디로 찾기',
  'new.search_hint': '이름을 입력하면 상대를 찾습니다.',
  'new.no_results': '검색 결과가 없습니다',
  'new.selected': '선택 {n}명',
  'new.group_title_placeholder': '그룹 이름 (선택)',
  'new.start_direct': '1:1 대화 시작',
  'new.start_group': '그룹 만들기',
  'new.reused': '이미 있는 대화로 이동합니다',

  'room.composer_placeholder': '메시지 입력',
  'room.send': '보내기',
  'room.load_older': '이전 메시지 더 보기',
  'room.empty': '첫 메시지를 보내 보세요',
  'room.info': '대화 정보',
  'room.today': '오늘',

  'info.participants': '참여자',
  'info.owner': '방장',
  'info.member': '멤버',
  'info.invite': '초대하기',
  'info.leave': '나가기',
  'info.leave_confirm': '이 대화에서 나가시겠어요?',
  'info.remove': '내보내기',
  'info.owner_only': '초대와 내보내기는 방장만 할 수 있습니다.',
  'info.direct_fixed': '1:1 대화는 참여자를 바꿀 수 없습니다.',

  'friends.title': '친구',
  'friends.requests': '요청함',
  'friends.add': '친구 추가',
  'friends.empty_title': '아직 친구가 없습니다',
  'friends.empty_body': '아이디나 닉네임으로 찾아 요청을 보내 보세요.',
  'friends.search_placeholder': '친구 검색',
  'friends.no_match': '검색 결과가 없습니다',
  'friends.chat': '대화하기',
  'friends.remove': '친구 끊기',
  'friends.remove_confirm': '{name} 님과의 친구를 끊을까요? 주고받은 대화는 그대로 남습니다.',

  'requests.incoming': '받은 요청',
  'requests.outgoing': '보낸 요청',
  'requests.accept': '수락',
  'requests.reject': '거절',
  'requests.cancel': '요청 취소',
  'requests.empty_incoming': '받은 요청이 없습니다',
  'requests.empty_outgoing': '보낸 요청이 없습니다',

  'add_friend.placeholder': '아이디 또는 닉네임',
  'add_friend.hint': '이름을 입력하면 상대를 찾습니다.',
  'add_friend.send': '요청',
  /** 요청 결과 — 전부 정상 흐름이라 오류가 아니라 안내로 보여준다. */
  'add_friend.result.requested': '{name} 님에게 요청을 보냈습니다.',
  'add_friend.result.accepted': '{name} 님과 친구가 되었습니다.',
  'add_friend.result.already_friends': '이미 친구입니다.',
  'add_friend.result.self': '자기 자신에게는 요청할 수 없습니다.',
  'add_friend.result.blocked': '요청을 보낼 수 없습니다.',
  'add_friend.result.limit_reached': '친구 수가 가득 찼습니다.',
  'add_friend.result.rejected_recently': '지금은 다시 요청할 수 없습니다.',

  'room.attach': '사진 첨부',
  'room.deleted': '삭제된 메시지입니다',
  'room.delete': '삭제',
  'room.delete_confirm': '이 메시지를 삭제할까요? 모두에게 보이지 않게 됩니다.',
  'room.search': '대화 검색',
  'search.placeholder': '메시지 검색',
  'search.empty': '검색 결과가 없습니다',
  'search.hint': '주고받은 메시지에서 찾습니다.',

  'info.rename': '대화 이름',
  'info.rename_placeholder': '대화 이름',
  'info.save': '저장',

  'moderation.actions': '이 메시지',
  'moderation.report': '신고',
  'moderation.block': '차단',
  'moderation.block_confirm': '{name} 님을 차단할까요? 메시지가 보이지 않고 친구 관계도 해제됩니다.',
  /** 차단 사실은 상대에게 알리지 않는다 — 알리면 우회 계정을 만드는 신호가 된다. */
  'moderation.block_done': '차단했습니다.',
  'moderation.blocked_message': '차단한 사용자의 메시지',
  'moderation.show_anyway': '보기',

  'report.title': '신고 사유',
  'report.reason.spam': '스팸·광고',
  'report.reason.abuse': '욕설·괴롭힘',
  'report.reason.sexual': '음란물',
  'report.reason.illegal': '불법 정보',
  'report.reason.other': '기타',
  'report.detail_placeholder': '자세한 내용 (선택)',
  /** 무엇이 함께 전달되는지 미리 알린다 — 신고는 사적 대화를 여는 행위다. */
  'report.snapshot_notice': '신고한 메시지와 앞뒤 {n}개가 함께 전달됩니다.',
  'report.submit': '신고하기',
  'report.done': '신고를 접수했습니다.',

  'blocks.title': '차단 목록',
  'blocks.empty': '차단한 사용자가 없습니다',
  'blocks.unblock': '차단 해제',

  'settings.account': '계정',
  'settings.language': '언어',
  'settings.notifications': '새 메시지 알림',
  'settings.logout': '로그아웃',
  'settings.version': '버전',

  'common.cancel': '취소',
  'common.confirm': '확인',
  'common.retry': '다시 시도',
  'common.error': '문제가 생겼습니다',
  'common.back': '뒤로',
} as const;

export type Catalog = Record<keyof typeof ko, string>;

const en: Catalog = {
  'app.name': 'Ondol Chat',
  'nav.conversations': 'Chats',
  'nav.new': 'New',
  'nav.settings': 'Settings',
  'nav.friends': 'Friends',
  'nav.back_to_list': 'Chats',
  'nav.back_to_friends': 'Friends',

  'login.title': 'Sign in with your Ondol account',
  'login.subtitle': 'Messages are sent as your signed-in account.',
  'login.id_placeholder': 'Username',
  'login.password_placeholder': 'Password',
  'login.submit': 'Sign in',
  'login.remember': 'Keep me signed in',
  'login.signup': 'Create account',
  'login.forgot': 'Forgot password',
  'login.or': 'or',
  'login.social.apple': 'Sign in with Apple',
  'login.social.kakao': 'Sign in with Kakao',
  'login.social.naver': 'Sign in with Naver',
  'login.social.google': 'Sign in with Google',
  'login.captcha_placeholder': 'Answer',
  'login.captcha_hint': 'A quick check to block automated sign-ins.',

  'login.error.invalid_credentials': 'That username or password is incorrect.',
  'login.error.captcha_required': 'Please solve the challenge below.',
  'login.error.too_many_attempts': 'Too many attempts. Please try again shortly.',
  'login.error.dormant_account': 'This account is dormant. Reactivate it on the web to continue.',
  'login.error.client_not_first_party': 'This app is not allowed to sign in. Please update to the latest version.',
  'login.error.network': 'Could not connect. Please check your network.',

  'login.validation.id_required': 'Please enter your username.',
  'login.validation.password_required': 'Please enter your password.',

  'withdrawal.title': 'This account is scheduled for deletion',
  'withdrawal.body': 'It will be permanently deleted on {date}. Restore it now to keep using it.',
  'withdrawal.restore': 'Restore account',
  'withdrawal.keep': 'Keep deletion',

  'list.empty_title': 'No conversations yet',
  'list.empty_body': 'Find someone under “New” to start chatting.',
  'list.group_members': '{n} members',
  'list.no_messages': 'No messages',
  'list.loading': 'Loading…',

  'new.search_placeholder': 'Search by nickname or username',
  'new.search_hint': 'Type a name to find someone.',
  'new.no_results': 'No results',
  'new.selected': '{n} selected',
  'new.group_title_placeholder': 'Group name (optional)',
  'new.start_direct': 'Start direct chat',
  'new.start_group': 'Create group',
  'new.reused': 'Opening the existing conversation',

  'room.composer_placeholder': 'Message',
  'room.send': 'Send',
  'room.load_older': 'Load older messages',
  'room.empty': 'Send the first message',
  'room.info': 'Conversation info',
  'room.today': 'Today',

  'info.participants': 'Participants',
  'info.owner': 'Owner',
  'info.member': 'Member',
  'info.invite': 'Invite',
  'info.leave': 'Leave',
  'info.leave_confirm': 'Leave this conversation?',
  'info.remove': 'Remove',
  'info.owner_only': 'Only the owner can invite or remove members.',
  'info.direct_fixed': 'Direct conversations have fixed participants.',

  'friends.title': 'Friends',
  'friends.requests': 'Requests',
  'friends.add': 'Add friend',
  'friends.empty_title': 'No friends yet',
  'friends.empty_body': 'Search by username or nickname and send a request.',
  'friends.search_placeholder': 'Search friends',
  'friends.no_match': 'No results',
  'friends.chat': 'Message',
  'friends.remove': 'Remove friend',
  'friends.remove_confirm': 'Remove {name} from friends? Your conversations stay as they are.',

  'requests.incoming': 'Received',
  'requests.outgoing': 'Sent',
  'requests.accept': 'Accept',
  'requests.reject': 'Decline',
  'requests.cancel': 'Cancel request',
  'requests.empty_incoming': 'No requests received',
  'requests.empty_outgoing': 'No requests sent',

  'add_friend.placeholder': 'Username or nickname',
  'add_friend.hint': 'Type a name to find someone.',
  'add_friend.send': 'Request',
  'add_friend.result.requested': 'Request sent to {name}.',
  'add_friend.result.accepted': 'You and {name} are now friends.',
  'add_friend.result.already_friends': 'Already friends.',
  'add_friend.result.self': 'You cannot send a request to yourself.',
  'add_friend.result.blocked': 'Cannot send a request.',
  'add_friend.result.limit_reached': 'Your friend list is full.',
  'add_friend.result.rejected_recently': 'You cannot request again right now.',

  'room.attach': 'Attach photo',
  'room.deleted': 'This message was deleted',
  'room.delete': 'Delete',
  'room.delete_confirm': 'Delete this message? It will disappear for everyone.',
  'room.search': 'Search chat',
  'search.placeholder': 'Search messages',
  'search.empty': 'No results',
  'search.hint': 'Searches messages you have exchanged.',

  'info.rename': 'Conversation name',
  'info.rename_placeholder': 'Conversation name',
  'info.save': 'Save',

  'moderation.actions': 'This message',
  'moderation.report': 'Report',
  'moderation.block': 'Block',
  'moderation.block_confirm': 'Block {name}? Their messages will be hidden and your friendship removed.',
  'moderation.block_done': 'Blocked.',
  'moderation.blocked_message': 'Message from a blocked user',
  'moderation.show_anyway': 'Show',

  'report.title': 'Reason',
  'report.reason.spam': 'Spam or ads',
  'report.reason.abuse': 'Abuse or harassment',
  'report.reason.sexual': 'Sexual content',
  'report.reason.illegal': 'Illegal content',
  'report.reason.other': 'Other',
  'report.detail_placeholder': 'Details (optional)',
  'report.snapshot_notice': 'The reported message and {n} messages around it will be included.',
  'report.submit': 'Submit report',
  'report.done': 'Report received.',

  'blocks.title': 'Blocked users',
  'blocks.empty': 'No blocked users',
  'blocks.unblock': 'Unblock',

  'settings.account': 'Account',
  'settings.language': 'Language',
  'settings.notifications': 'New message alerts',
  'settings.logout': 'Sign out',
  'settings.version': 'Version',

  'common.cancel': 'Cancel',
  'common.confirm': 'OK',
  'common.retry': 'Try again',
  'common.error': 'Something went wrong',
  'common.back': 'Back',
};

const ja: Catalog = {
  'app.name': 'Ondol Chat',
  'nav.conversations': 'チャット',
  'nav.new': '新規',
  'nav.settings': '設定',
  'nav.friends': '友だち',
  'nav.back_to_list': 'チャット一覧',
  'nav.back_to_friends': '友だち一覧',

  'login.title': 'Ondol アカウントで始める',
  'login.subtitle': 'メッセージはログイン中のアカウントで送信されます。',
  'login.id_placeholder': 'ID',
  'login.password_placeholder': 'パスワード',
  'login.submit': 'ログイン',
  'login.remember': 'ログイン状態を保持',
  'login.signup': '新規登録',
  'login.forgot': 'パスワードを忘れた',
  'login.or': 'または',
  'login.social.apple': 'Apple でログイン',
  'login.social.kakao': 'カカオでログイン',
  'login.social.naver': 'ネイバーでログイン',
  'login.social.google': 'Google でログイン',
  'login.captcha_placeholder': '答えを入力',
  'login.captcha_hint': '自動ログインを防ぐための確認です。',

  'login.error.invalid_credentials': 'ID またはパスワードが正しくありません。',
  'login.error.captcha_required': '下の問題の答えを入力してください。',
  'login.error.too_many_attempts': '試行回数が多すぎます。しばらくしてからお試しください。',
  'login.error.dormant_account': '休眠アカウントです。ウェブで解除してからご利用ください。',
  'login.error.client_not_first_party': 'このアプリはログインできません。最新版に更新してください。',
  'login.error.network': '接続できませんでした。ネットワークをご確認ください。',

  'login.validation.id_required': 'ID を入力してください。',
  'login.validation.password_required': 'パスワードを入力してください。',

  'withdrawal.title': '削除予約中のアカウントです',
  'withdrawal.body': '{date} に完全に削除されます。今すぐ復元すれば継続して利用できます。',
  'withdrawal.restore': 'アカウントを復元',
  'withdrawal.keep': '削除を維持',

  'list.empty_title': 'まだ会話がありません',
  'list.empty_body': '「新規」から相手を探して始めましょう。',
  'list.group_members': '{n}人',
  'list.no_messages': 'メッセージがありません',
  'list.loading': '読み込み中…',

  'new.search_placeholder': 'ニックネームまたはIDで検索',
  'new.search_hint': '名前を入力すると相手を検索します。',
  'new.no_results': '結果がありません',
  'new.selected': '{n}人選択中',
  'new.group_title_placeholder': 'グループ名（任意）',
  'new.start_direct': '1:1 チャットを開始',
  'new.start_group': 'グループを作成',
  'new.reused': '既存の会話を開きます',

  'room.composer_placeholder': 'メッセージ',
  'room.send': '送信',
  'room.load_older': '以前のメッセージを読み込む',
  'room.empty': '最初のメッセージを送ってみましょう',
  'room.info': '会話の情報',
  'room.today': '今日',

  'info.participants': '参加者',
  'info.owner': '方長',
  'info.member': 'メンバー',
  'info.invite': '招待',
  'info.leave': '退出',
  'info.leave_confirm': 'この会話から退出しますか？',
  'info.remove': '退出させる',
  'info.owner_only': '招待と退出させる操作は方長のみ可能です。',
  'info.direct_fixed': '1:1 の会話は参加者を変更できません。',

  'friends.title': '友だち',
  'friends.requests': 'リクエスト',
  'friends.add': '友だち追加',
  'friends.empty_title': 'まだ友だちがいません',
  'friends.empty_body': 'ID またはニックネームで検索してリクエストを送りましょう。',
  'friends.search_placeholder': '友だちを検索',
  'friends.no_match': '結果がありません',
  'friends.chat': 'チャット',
  'friends.remove': '友だちを解除',
  'friends.remove_confirm': '{name} さんとの友だちを解除しますか？ やり取りした会話はそのまま残ります。',

  'requests.incoming': '受信',
  'requests.outgoing': '送信',
  'requests.accept': '承認',
  'requests.reject': '拒否',
  'requests.cancel': 'リクエストを取消',
  'requests.empty_incoming': '受信したリクエストはありません',
  'requests.empty_outgoing': '送信したリクエストはありません',

  'add_friend.placeholder': 'ID またはニックネーム',
  'add_friend.hint': '名前を入力すると相手を検索します。',
  'add_friend.send': 'リクエスト',
  'add_friend.result.requested': '{name} さんにリクエストを送りました。',
  'add_friend.result.accepted': '{name} さんと友だちになりました。',
  'add_friend.result.already_friends': 'すでに友だちです。',
  'add_friend.result.self': '自分自身にはリクエストできません。',
  'add_friend.result.blocked': 'リクエストを送れません。',
  'add_friend.result.limit_reached': '友だちの数が上限に達しています。',
  'add_friend.result.rejected_recently': '今はもう一度リクエストできません。',

  'room.attach': '写真を添付',
  'room.deleted': '削除されたメッセージです',
  'room.delete': '削除',
  'room.delete_confirm': 'このメッセージを削除しますか？ 全員に表示されなくなります。',
  'room.search': '会話を検索',
  'search.placeholder': 'メッセージを検索',
  'search.empty': '結果がありません',
  'search.hint': 'やり取りしたメッセージから検索します。',

  'info.rename': '会話の名前',
  'info.rename_placeholder': '会話の名前',
  'info.save': '保存',

  'moderation.actions': 'このメッセージ',
  'moderation.report': '通報',
  'moderation.block': 'ブロック',
  'moderation.block_confirm': '{name} さんをブロックしますか？ メッセージが表示されなくなり、友だち関係も解除されます。',
  'moderation.block_done': 'ブロックしました。',
  'moderation.blocked_message': 'ブロックした相手のメッセージ',
  'moderation.show_anyway': '表示',

  'report.title': '通報の理由',
  'report.reason.spam': 'スパム・広告',
  'report.reason.abuse': '暴言・嫌がらせ',
  'report.reason.sexual': 'わいせつな内容',
  'report.reason.illegal': '違法な情報',
  'report.reason.other': 'その他',
  'report.detail_placeholder': '詳細（任意）',
  'report.snapshot_notice': '通報したメッセージと前後 {n} 件が一緒に送られます。',
  'report.submit': '通報する',
  'report.done': '通報を受け付けました。',

  'blocks.title': 'ブロックリスト',
  'blocks.empty': 'ブロックした相手はいません',
  'blocks.unblock': 'ブロック解除',

  'settings.account': 'アカウント',
  'settings.language': '言語',
  'settings.notifications': '新着メッセージ通知',
  'settings.logout': 'ログアウト',
  'settings.version': 'バージョン',

  'common.cancel': 'キャンセル',
  'common.confirm': 'OK',
  'common.retry': '再試行',
  'common.error': '問題が発生しました',
  'common.back': '戻る',
};

const CATALOGS: Record<Lang, Catalog> = { ko, en, ja };

export type MessageKey = keyof Catalog;

/** 보간은 서버와 같은 `{name}` 형식 — 문자열 치환 하나로 끝낸다. */
export function translate(lang: Lang, key: MessageKey, params?: Record<string, string | number>): string {
  const raw = CATALOGS[lang][key] ?? CATALOGS.ko[key] ?? key;
  if (!params) return raw;
  return Object.entries(params).reduce((acc, [k, v]) => acc.replaceAll(`{${k}}`, String(v)), raw);
}

/** 화면에서 쓰는 훅 — 언어가 바뀌면 다시 그려진다. */
export function useT() {
  const lang = useSessionStore((s) => s.lang);
  return (key: MessageKey, params?: Record<string, string | number>) => translate(lang, key, params);
}

export const LANGS: { code: Lang; label: string }[] = [
  { code: 'ko', label: '한국어' },
  { code: 'en', label: 'English' },
  { code: 'ja', label: '日本語' },
];
