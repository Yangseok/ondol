// blog 프런트 사전 (D-111 §6)
import type { Lang } from "@ondol/front-lib";

const dict = {
  ko: {
    masthead: "로그", tagline: "서버 렌더와 헤드리스, 러스트 CMS를 만들며 남기는 기록 · 헤드리스(Next.js) 렌더",
    read: "읽기 →", hits: "조회", all_posts: "전체",
    comments: "댓글", no_comments: "아직 댓글이 없습니다.",
    err_load: "백엔드에서 글을 불러오지 못했습니다. blog 백엔드(:3003)가 기동 중인지 확인하세요.",
    to_list: "← 목록으로",
    footer: "헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)",
  },
  en: {
    masthead: "The Log", tagline: "Notes on server rendering, headless, and building a Rust CMS · headless (Next.js)",
    read: "Read →", hits: "views", all_posts: "All",
    comments: "Comments", no_comments: "No comments yet.",
    err_load: "Couldn't load posts. Make sure the blog backend (:3003) is running.",
    to_list: "← Back to list",
    footer: "Headless (Next.js) · Track B · Ondol derived portfolio (D-111)",
  },
  ja: {
    masthead: "ログ", tagline: "サーバーレンダリングとヘッドレス、Rust CMSの記録 · ヘッドレス(Next.js)",
    read: "読む →", hits: "閲覧", all_posts: "すべて",
    comments: "コメント", no_comments: "まだコメントはありません。",
    err_load: "記事の読み込みに失敗しました。blogバックエンド(:3003)を確認してください。",
    to_list: "← 一覧へ",
    footer: "ヘッドレス(Next.js) · トラックB · Ondol派生ポートフォリオ (D-111)",
  },
} as const;

export const t = (lang: Lang) => dict[lang];
