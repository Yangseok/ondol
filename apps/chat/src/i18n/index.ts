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
  /** iOS 뒤로가기 버튼 라벨 — 짧아야 잘리지 않는다. */
  'nav.back_to_list': '대화 목록',

  'login.title': 'Ondol 계정으로 시작하기',
  'login.subtitle': '대화는 로그인한 계정으로 주고받습니다.',
  'login.cta': 'Ondol 계정으로 로그인',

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
  'nav.back_to_list': 'Chats',

  'login.title': 'Sign in with your Ondol account',
  'login.subtitle': 'Messages are sent as your signed-in account.',
  'login.cta': 'Sign in with Ondol',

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
  'nav.back_to_list': 'チャット一覧',

  'login.title': 'Ondol アカウントで始める',
  'login.subtitle': 'メッセージはログイン中のアカウントで送信されます。',
  'login.cta': 'Ondol アカウントでログイン',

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
