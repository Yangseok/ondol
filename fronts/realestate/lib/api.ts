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

export type { SiteData, PostRow, PostList, PostDetail, MenuNode } from "@ondol/front-lib";
