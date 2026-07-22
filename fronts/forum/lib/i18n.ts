// forum 프런트 사전 (D-111 §6)
import type { Lang } from "@ondol/front-lib";

const dict = {
  ko: {
    banner_title: "질문·답변",
    banner_desc: "막히는 문제를 올리고 서로 답하는 Q&A · 헤드리스(Next.js) 렌더",
    stats: (n: number, s: number) => `${n}개 스레드 · ✓ ${s} 해결`,
    ask: "질문하기",
    chip_all: "전체", chip_q: "질문", chip_a: "답변", chip_solved: "해결됨",
    err_load: "백엔드에서 스레드를 불러오지 못했습니다. forum 백엔드(:3002)가 기동 중인지 확인하세요.",
    detail_board: "질문·답변", hits: "조회", helpful: "▲ 도움이 됐어요", to_list: "목록으로",
    answers: "답변", no_answers: "아직 답변이 없습니다.",
    boards: "포럼", board_ask: "질문·답변", board_dev: "개발 토론",
    footer: "헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)",
    profile_posts: "작성한 글", profile_joined: "가입", profile_none: "작성한 글이 없습니다.", profile_notfound: "회원을 찾을 수 없습니다.",
  },
  en: {
    banner_title: "Q&A",
    banner_desc: "Ask and answer together · headless (Next.js)",
    stats: (n: number, s: number) => `${n} threads · ✓ ${s} solved`,
    ask: "Ask a question",
    chip_all: "All", chip_q: "Question", chip_a: "Answer", chip_solved: "Solved",
    err_load: "Couldn't load threads. Make sure the forum backend (:3002) is running.",
    detail_board: "Q&A", hits: "Views", helpful: "▲ Helpful", to_list: "Back to list",
    answers: "Answers", no_answers: "No answers yet.",
    boards: "Forums", board_ask: "Q&A", board_dev: "Dev Talk",
    footer: "Headless (Next.js) · Track B · Ondol derived portfolio (D-111)",
    profile_posts: "Posts", profile_joined: "Joined", profile_none: "No posts yet.", profile_notfound: "Member not found.",
  },
  ja: {
    banner_title: "Q&A",
    banner_desc: "困りごとを共有して答え合う · ヘッドレス(Next.js)",
    stats: (n: number, s: number) => `${n}件のスレッド · ✓ ${s} 解決`,
    ask: "質問する",
    chip_all: "すべて", chip_q: "質問", chip_a: "回答", chip_solved: "解決済み",
    err_load: "スレッドの読み込みに失敗しました。forumバックエンド(:3002)を確認してください。",
    detail_board: "Q&A", hits: "閲覧", helpful: "▲ 役に立った", to_list: "一覧へ",
    answers: "回答", no_answers: "まだ回答はありません。",
    boards: "フォーラム", board_ask: "Q&A", board_dev: "開発トーク",
    footer: "ヘッドレス(Next.js) · トラックB · Ondol派生ポートフォリオ (D-111)",
    profile_posts: "投稿", profile_joined: "登録", profile_none: "投稿がありません。", profile_notfound: "会員が見つかりません。",
  },
} as const;

export const t = (lang: Lang) => dict[lang];
