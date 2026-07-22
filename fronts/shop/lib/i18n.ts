// shop 프런트 사전 (D-111 §6)
import type { Lang } from "@ondol/front-lib";

const dict = {
  ko: {
    cart: "🛒 장바구니", hero_kicker: "Summer Collection", hero_title: "여름을 담다",
    hero_desc: "미니멀한 생활 도구 · 헤드리스(Next.js) 렌더", hero_cta: "지금 쇼핑 →",
    won: "원", cat_all: "전체", low_stock: (n: number) => `품절 임박 · ${n}개`,
    add_cart: "장바구니에 담기", stock: (n: number) => `재고 ${n}개 · 오늘 주문 시 내일 출발`,
    reviews: "구매 후기", no_reviews: "아직 후기가 없습니다.",
    review_count: (n: number) => `후기 ${n}개`,
    to_list: "← 목록으로",
    err_load: "백엔드에서 상품을 불러오지 못했습니다. shop 백엔드(:3006)가 기동 중인지 확인하세요.",
    err_item: "상품을 불러오지 못했습니다.",
    footer: "헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)",
  },
  en: {
    cart: "🛒 Cart", hero_kicker: "Summer Collection", hero_title: "Carry the summer",
    hero_desc: "Minimal everyday goods · headless (Next.js)", hero_cta: "Shop now →",
    won: "KRW", cat_all: "All", low_stock: (n: number) => `Low stock · ${n} left`,
    add_cart: "Add to cart", stock: (n: number) => `${n} in stock · ships tomorrow`,
    reviews: "Reviews", no_reviews: "No reviews yet.",
    review_count: (n: number) => `${n} review${n === 1 ? "" : "s"}`,
    to_list: "← Back to list",
    err_load: "Couldn't load products. Make sure the shop backend (:3006) is running.",
    err_item: "Couldn't load this product.",
    footer: "Headless (Next.js) · Track B · Ondol derived portfolio (D-111)",
  },
  ja: {
    cart: "🛒 カート", hero_kicker: "Summer Collection", hero_title: "夏をつめて",
    hero_desc: "ミニマルな生活道具 · ヘッドレス(Next.js)", hero_cta: "今すぐ購入 →",
    won: "ウォン", cat_all: "すべて", low_stock: (n: number) => `残りわずか · ${n}個`,
    add_cart: "カートに入れる", stock: (n: number) => `在庫${n}個 · 本日注文で明日発送`,
    reviews: "購入レビュー", no_reviews: "まだレビューはありません。",
    review_count: (n: number) => `レビュー${n}件`,
    to_list: "← 一覧へ",
    err_load: "商品の読み込みに失敗しました。shopバックエンド(:3006)を確認してください。",
    err_item: "商品を読み込めませんでした。",
    footer: "ヘッドレス(Next.js) · トラックB · Ondol派生ポートフォリオ (D-111)",
  },
} as const;

export const t = (lang: Lang) => dict[lang];
