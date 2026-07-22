// wiki 프런트 사전 (D-111 §6)
import type { Lang } from "@ondol/front-lib";

const dict = {
  ko: {
    search_kbd: "⌘K 검색", docs: "문서", updated: "최종 수정", no_docs: "문서가 없습니다.", recent: "최근 변경",
    err_load: "백엔드에서 문서를 불러오지 못했습니다. wiki 백엔드(:3005)가 기동 중인지 확인하세요.",
    err_doc: "문서를 불러오지 못했습니다:",
    footer: "헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)",
  },
  en: {
    search_kbd: "⌘K Search", docs: "Docs", updated: "Last updated", no_docs: "No documents yet.", recent: "Recent changes",
    err_load: "Couldn't load documents. Make sure the wiki backend (:3005) is running.",
    err_doc: "Couldn't load document:",
    footer: "Headless (Next.js) · Track B · Ondol derived portfolio (D-111)",
  },
  ja: {
    search_kbd: "⌘K 検索", docs: "ドキュメント", updated: "最終更新", no_docs: "ドキュメントがありません。", recent: "最近の変更",
    err_load: "ドキュメントの読み込みに失敗しました。wikiバックエンド(:3005)を確認してください。",
    err_doc: "ドキュメントを読み込めませんでした:",
    footer: "ヘッドレス(Next.js) · トラックB · Ondol派生ポートフォリオ (D-111)",
  },
} as const;

export const t = (lang: Lang) => dict[lang];
