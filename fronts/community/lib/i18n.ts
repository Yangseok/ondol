// community 프런트 사전 (D-111 §6) — 앱이 하드코딩하던 UI 문구를 3언어로.
// 시드 콘텐츠(글)는 데이터라 번역하지 않는다(D-093 파생 정책).
import type { Lang } from "@ondol/front-lib";

const dict = {
  ko: {
    search_ph: "갤러리 검색",
    tab_best: "개념글", tab_all: "전체글", tab_notice: "공지",
    write: "✏ 글쓰기",
    banner_title: "디자인 갤러리",
    banner_desc: "작업물·레퍼런스·질문 · 헤드리스(Next.js) 렌더",
    unit_posts: "글", unit_hits: "조회",
    th_no: "번호", th_title: "제목", th_author: "작성자", th_date: "날짜", th_hits: "조회", th_likes: "추천",
    realtime: "🔥 실시간 개념글",
    err_load: "백엔드에서 갤러리 글을 불러오지 못했습니다. community 백엔드(:3001)가 기동 중인지 확인하세요.",
    detail_board: "디자인 갤러리",
    hits: "조회", like: "👍 추천", to_list: "목록으로",
    comments: "댓글", no_comments: "아직 댓글이 없습니다.",
    boards: "갤러리", board_gd: "디자인 갤러리", board_talk: "자유 갤러리",
    footer: "헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)",
    profile_posts: "작성한 글", profile_joined: "가입", profile_none: "작성한 글이 없습니다.", profile_notfound: "회원을 찾을 수 없습니다.",
  },
  en: {
    search_ph: "Search gallery",
    tab_best: "Best", tab_all: "All", tab_notice: "Notice",
    write: "✏ Write",
    banner_title: "Design Gallery",
    banner_desc: "Work, references & questions · headless (Next.js)",
    unit_posts: "posts", unit_hits: "views",
    th_no: "No.", th_title: "Title", th_author: "Author", th_date: "Date", th_hits: "Views", th_likes: "Likes",
    realtime: "🔥 Trending now",
    err_load: "Couldn't load gallery posts. Make sure the community backend (:3001) is running.",
    detail_board: "Design Gallery",
    hits: "Views", like: "👍 Like", to_list: "Back to list",
    comments: "Comments", no_comments: "No comments yet.",
    boards: "Galleries", board_gd: "Design Gallery", board_talk: "Open Gallery",
    footer: "Headless (Next.js) · Track B · Ondol derived portfolio (D-111)",
    profile_posts: "Posts", profile_joined: "Joined", profile_none: "No posts yet.", profile_notfound: "Member not found.",
  },
  ja: {
    search_ph: "ギャラリー検索",
    tab_best: "ベスト", tab_all: "すべて", tab_notice: "お知らせ",
    write: "✏ 投稿",
    banner_title: "デザインギャラリー",
    banner_desc: "作品・資料・質問 · ヘッドレス(Next.js)",
    unit_posts: "件", unit_hits: "閲覧",
    th_no: "番号", th_title: "タイトル", th_author: "投稿者", th_date: "日付", th_hits: "閲覧", th_likes: "推薦",
    realtime: "🔥 リアルタイムベスト",
    err_load: "ギャラリーの読み込みに失敗しました。communityバックエンド(:3001)を確認してください。",
    detail_board: "デザインギャラリー",
    hits: "閲覧", like: "👍 推薦", to_list: "一覧へ",
    comments: "コメント", no_comments: "まだコメントはありません。",
    boards: "ギャラリー", board_gd: "デザインギャラリー", board_talk: "自由ギャラリー",
    footer: "ヘッドレス(Next.js) · トラックB · Ondol派生ポートフォリオ (D-111)",
    profile_posts: "投稿", profile_joined: "登録", profile_none: "投稿がありません。", profile_notfound: "会員が見つかりません。",
  },
} as const;

export type Keys = keyof (typeof dict)["ko"];
export const t = (lang: Lang) => (k: Keys) => dict[lang][k];
