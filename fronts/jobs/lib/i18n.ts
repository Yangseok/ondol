// jobs 프런트 사전 (D-111 §6). 직무 값(개발/디자인 등)은 시드 데이터라 라벨만 번역, 값은 유지.
import type { Lang } from "@ondol/front-lib";

const dict = {
  ko: {
    resume: "이력서 등록", title: "채용 공고",
    sub: (n: number, cat: string) => (cat ? `${cat} 포지션 ${n}개` : `지금 뽑는 포지션 ${n}개`) + " · 헤드리스(Next.js) 렌더",
    chip_all: "전체", cats: { "개발": "개발", "디자인": "디자인", "마케팅": "마케팅", "기획": "기획" } as Record<string, string>,
    region_label: "지역", career_label: "경력", career_new: "신입가능",
    regions: { "서울": "서울", "판교": "판교" } as Record<string, string>,
    apply_arrow: "지원 →", apply: "지원하기", scrap: "☆ 스크랩",
    exp: "경력·신입", full_time: "정규직",
    err_load: "백엔드에서 공고를 불러오지 못했습니다. jobs 백엔드(:3007)가 기동 중인지 확인하세요.",
    err_item: "공고를 불러오지 못했습니다.", to_list: "← 목록으로",
    footer: "헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)",
  },
  en: {
    resume: "Upload résumé", title: "Open positions",
    sub: (n: number, cat: string) => (cat ? `${n} ${cat} positions` : `${n} positions hiring now`) + " · headless (Next.js)",
    chip_all: "All", cats: { "개발": "Engineering", "디자인": "Design", "마케팅": "Marketing", "기획": "Product" } as Record<string, string>,
    region_label: "Region", career_label: "Career", career_new: "Entry-level OK",
    regions: { "서울": "Seoul", "판교": "Pangyo" } as Record<string, string>,
    apply_arrow: "Apply →", apply: "Apply", scrap: "☆ Save",
    exp: "All levels", full_time: "Full-time",
    err_load: "Couldn't load postings. Make sure the jobs backend (:3007) is running.",
    err_item: "Couldn't load this posting.", to_list: "← Back to list",
    footer: "Headless (Next.js) · Track B · Ondol derived portfolio (D-111)",
  },
  ja: {
    resume: "履歴書登録", title: "採用情報",
    sub: (n: number, cat: string) => (cat ? `${cat}ポジション ${n}件` : `募集中ポジション ${n}件`) + " · ヘッドレス(Next.js)",
    chip_all: "すべて", cats: { "개발": "開発", "디자인": "デザイン", "마케팅": "マーケ", "기획": "企画" } as Record<string, string>,
    region_label: "地域", career_label: "経験", career_new: "新卒可",
    regions: { "서울": "ソウル", "판교": "パンギョ" } as Record<string, string>,
    apply_arrow: "応募 →", apply: "応募する", scrap: "☆ 保存",
    exp: "経験不問", full_time: "正社員",
    err_load: "求人の読み込みに失敗しました。jobsバックエンド(:3007)を確認してください。",
    err_item: "求人を読み込めませんでした。", to_list: "← 一覧へ",
    footer: "ヘッドレス(Next.js) · トラックB · Ondol派生ポートフォリオ (D-111)",
  },
} as const;

export const t = (lang: Lang) => dict[lang];
