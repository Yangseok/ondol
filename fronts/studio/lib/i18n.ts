// studio 프런트 사전 (D-111 §6)
import type { Lang } from "@ondol/front-lib";

const dict = {
  ko: {
    shelf: "서재", shelf_sub: "발행된 책 · 헤드리스(Next.js) 렌더",
    sections: (n: number) => `${n}개 절`,
    err_shelf: "백엔드에서 서가를 불러오지 못했습니다. studio 백엔드(:3010)가 기동 중인지 확인하세요.",
    err_book: "책을 불러오지 못했습니다.", err_node: "본문을 불러오지 못했습니다.",
    to_shelf: "← 서재로", to_toc: "← 목차",
    footer: "헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111/D-112)",
  },
  en: {
    shelf: "Library", shelf_sub: "Published books · headless (Next.js)",
    sections: (n: number) => `${n} sections`,
    err_shelf: "Couldn't load the shelf. Make sure the studio backend (:3010) is running.",
    err_book: "Couldn't load this book.", err_node: "Couldn't load this section.",
    to_shelf: "← Library", to_toc: "← Contents",
    footer: "Headless (Next.js) · Track B · Ondol derived portfolio (D-111/D-112)",
  },
  ja: {
    shelf: "書斎", shelf_sub: "公開された本 · ヘッドレス(Next.js)",
    sections: (n: number) => `${n}節`,
    err_shelf: "書斎の読み込みに失敗しました。studioバックエンド(:3010)を確認してください。",
    err_book: "本を読み込めませんでした。", err_node: "本文を読み込めませんでした。",
    to_shelf: "← 書斎へ", to_toc: "← 目次",
    footer: "ヘッドレス(Next.js) · トラックB · Ondol派生ポートフォリオ (D-111/D-112)",
  },
} as const;

export const t = (lang: Lang) => dict[lang];
