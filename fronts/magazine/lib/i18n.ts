// magazine 프런트 사전 (D-111 §6)
import type { Lang } from "@ondol/front-lib";

const dict = {
  ko: {
    masthead: "피처", tagline: "테크·컬처·인터뷰를 다루는 편집 매거진 · 헤드리스(Next.js) 렌더",
    cover_kicker: "커버 스토리", hits: "조회", section: "피처", all_sections: "전체",
    comments: "댓글", no_comments: "아직 댓글이 없습니다.",
    err_load: "백엔드에서 기사를 불러오지 못했습니다. magazine 백엔드(:3004)가 기동 중인지 확인하세요.",
    to_list: "← 목록으로",
    footer: "헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)",
  },
  en: {
    masthead: "The Feature", tagline: "An edited magazine on tech, culture and interviews · headless (Next.js)",
    cover_kicker: "Cover story", hits: "views", section: "Feature", all_sections: "All",
    comments: "Comments", no_comments: "No comments yet.",
    err_load: "Couldn't load articles. Make sure the magazine backend (:3004) is running.",
    to_list: "← Back to list",
    footer: "Headless (Next.js) · Track B · Ondol derived portfolio (D-111)",
  },
  ja: {
    masthead: "フィーチャー", tagline: "テック・カルチャー・インタビューの編集マガジン · ヘッドレス(Next.js)",
    cover_kicker: "カバーストーリー", hits: "閲覧", section: "フィーチャー", all_sections: "すべて",
    comments: "コメント", no_comments: "まだコメントはありません。",
    err_load: "記事の読み込みに失敗しました。magazineバックエンド(:3004)を確認してください。",
    to_list: "← 一覧へ",
    footer: "ヘッドレス(Next.js) · トラックB · Ondol派生ポートフォリオ (D-111)",
  },
} as const;

export const t = (lang: Lang) => dict[lang];
