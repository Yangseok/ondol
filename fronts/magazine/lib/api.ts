// magazine 프런트의 얇은 어댑터 — 공유 라이브러리(@ondol/front-lib)로 위임 (D-111).
// 데모 클라이언트 자격은 고정값(백엔드 시드와 동일). base 만 env 로 덮어쓸 수 있다.
import { createOndolClient, tokensToCss as _tokensToCss } from "@ondol/front-lib";

const cms = createOndolClient({
  tag: "magazine",
  scope: "board:read search:read",
  base: process.env.CMS_BASE_URL || "http://127.0.0.1:3004",
  clientId: "magazine-headless",
  clientSecret: "magazine-headless-demo-secret",
});

export const getSite = () => cms.getSite();
export const getPosts = (slug: string, cat = "", page = 1) => cms.getPosts(slug, cat, page);
export const getPost = (id: string | number) => cms.getPost(id);
export const search = (q: string) => cms.search(q);
export const assetUrl = (path: string) => cms.assetUrl(path);
export const tokensToCss = _tokensToCss;

export type { SiteData, PostRow, PostList, PostDetail, MenuNode, SearchResult } from "@ondol/front-lib";
