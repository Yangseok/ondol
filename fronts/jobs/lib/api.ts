// jobs 프런트의 얇은 어댑터 — 공유 라이브러리(@ondol/front-lib)로 위임 (D-111).
import { createOndolClient, tokensToCss as _tokensToCss } from "@ondol/front-lib";

const cms = createOndolClient({
  tag: "jobs",
  base: process.env.CMS_BASE_URL || "http://127.0.0.1:3007",
  clientId: "jobs-headless",
  clientSecret: "jobs-headless-demo-secret",
});

export const getSite = () => cms.getSite();
export const getPosts = (slug: string, cat?: string) => cms.getPosts(slug, cat);
export const getPost = (id: string | number) => cms.getPost(id);
export const tokensToCss = _tokensToCss;

export type { SiteData, PostRow, PostList, PostDetail, MenuNode } from "@ondol/front-lib";
