// realestate 프런트 사전 (D-111 §6). 거래유형 값(전세/월세/매매)은 데이터라 라벨만 번역.
import type { Lang } from "@ondol/front-lib";

const dict = {
  ko: {
    title: "매물",
    sub: (n: number, cat: string) => `${cat || "전세·월세·매매"} ${n}건 · 헤드리스(Next.js) 렌더`,
    chip_all: "전체", deals: { "전세": "전세", "월세": "월세", "매매": "매매" } as Record<string, string>,
    area_label: "면적", areas: { small: "소형 ~40㎡", medium: "중형 40~70㎡", large: "대형 70㎡~" } as Record<string, string>,
    map_label: "매물 지도", visit: "방문 예약", inquiry: "☎ 문의", location: "위치",
    err_load: "백엔드에서 매물을 불러오지 못했습니다. realestate 백엔드(:3008)가 기동 중인지 확인하세요.",
    err_item: "매물을 불러오지 못했습니다.", to_list: "← 목록으로",
    footer: "헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)",
  },
  en: {
    title: "Listings",
    sub: (n: number, cat: string) => `${n} ${cat || "jeonse · monthly · sale"} listings · headless (Next.js)`,
    chip_all: "All", deals: { "전세": "Jeonse", "월세": "Monthly", "매매": "Sale" } as Record<string, string>,
    area_label: "Area", areas: { small: "Small ~40㎡", medium: "Mid 40~70㎡", large: "Large 70㎡~" } as Record<string, string>,
    map_label: "Listings map", visit: "Book a visit", inquiry: "☎ Contact", location: "Location",
    err_load: "Couldn't load listings. Make sure the realestate backend (:3008) is running.",
    err_item: "Couldn't load this listing.", to_list: "← Back to list",
    footer: "Headless (Next.js) · Track B · Ondol derived portfolio (D-111)",
  },
  ja: {
    title: "物件",
    sub: (n: number, cat: string) => `${cat || "チョンセ・月세・売買"} ${n}件 · ヘッドレス(Next.js)`,
    chip_all: "すべて", deals: { "전세": "チョンセ", "월세": "月세", "매매": "売買" } as Record<string, string>,
    area_label: "面積", areas: { small: "小型 ~40㎡", medium: "中型 40~70㎡", large: "大型 70㎡~" } as Record<string, string>,
    map_label: "物件マップ", visit: "内見予約", inquiry: "☎ お問い合わせ", location: "所在地",
    err_load: "物件の読み込みに失敗しました。realestateバックエンド(:3008)を確認してください。",
    err_item: "物件を読み込めませんでした。", to_list: "← 一覧へ",
    footer: "ヘッドレス(Next.js) · トラックB · Ondol派生ポートフォリオ (D-111)",
  },
} as const;

export const t = (lang: Lang) => dict[lang];
