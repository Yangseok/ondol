// community 프런트의 얇은 어댑터 — 공유 라이브러리(@ondol/front-lib)로 위임 (D-111).
// base/자격 기본값을 여기서 주입해 env 없이도 동작(고정 데모 클라이언트).
import { createOndolClient, tokensToCss as _tokensToCss } from "@ondol/front-lib";

const cms = createOndolClient({
  tag: "community",
  scope: "board:read search:read",
  base: process.env.CMS_BASE_URL ?? "http://127.0.0.1:3001",
  clientId: process.env.CMS_CLIENT_ID ?? "community-headless",
  clientSecret: process.env.CMS_CLIENT_SECRET ?? "community-headless-demo-secret",
});

export const getSite = () => cms.getSite();
export const getPosts = (slug: string, cat = "", page = 1) => cms.getPosts(slug, cat, page);
export const getPost = (id: string | number) => cms.getPost(id);
export const search = (q: string) => cms.search(q);
export const tokensToCss = _tokensToCss;

export type { SiteData, PostRow, PostList, PostDetail, MenuNode, SearchResult } from "@ondol/front-lib";
