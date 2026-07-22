// realestate 프런트의 얇은 어댑터 — 공유 라이브러리(@ondol/front-lib)로 위임 (D-111).
import { createOndolClient, tokensToCss as _tokensToCss } from "@ondol/front-lib";

const cms = createOndolClient({
  tag: "realestate",
  base: process.env.CMS_BASE_URL || "http://127.0.0.1:3008",
  clientId: "realestate-headless",
  clientSecret: "realestate-headless-demo-secret",
});

export const getSite = () => cms.getSite();
export const getPosts = (slug: string, cat = "", page = 1) => cms.getPosts(slug, cat, page);
export const getPost = (id: string | number) => cms.getPost(id);
export const assetUrl = (path: string) => cms.assetUrl(path);
export const tokensToCss = _tokensToCss;
/** 지도 핀 소스 — 사이트 공개 라우트(/re/geo.json, D-114). 서버 컴포넌트에서 fetch */
export interface GeoPin { id: number; title: string; deal: string; price: string; lat: number; lng: number }
export async function getGeoPins(): Promise<GeoPin[]> {
  const base = process.env.CMS_BASE_URL || "http://127.0.0.1:3008";
  const res = await fetch(`${base}/re/geo.json`, { next: { revalidate: 60, tags: ["realestate"] } });
  if (!res.ok) throw new Error(`Ondol /re/geo.json → ${res.status}`);
  return res.json() as Promise<GeoPin[]>;
}

// 구조화 매물 검색 (D-128) — 사이트 전용 /re/search.json(거래유형·면적 밴드 필터).
// 코어 헤드리스 목록 API(cat만)를 넘어서는 고급 필터 소스(geo.json 패턴).
export interface ListingRow {
  id: number;
  title: string;
  deal: string;
  price: string;
  area_m2: number;
  floor: number;
  district: string;
  cover: string;
}
export async function getListings(deal = "", area = ""): Promise<ListingRow[]> {
  const base = process.env.CMS_BASE_URL || "http://127.0.0.1:3008";
  const qs = new URLSearchParams();
  if (deal) qs.set("deal", deal);
  if (area) qs.set("area", area);
  const q = qs.toString();
  const res = await fetch(`${base}/re/search.json${q ? `?${q}` : ""}`, {
    next: { revalidate: 60, tags: ["realestate"] },
  });
  if (!res.ok) throw new Error(`Ondol /re/search.json → ${res.status}`);
  return res.json() as Promise<ListingRow[]>;
}

export type { SiteData, PostRow, PostList, PostDetail, MenuNode } from "@ondol/front-lib";
