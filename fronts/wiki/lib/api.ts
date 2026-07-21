// wiki 프런트의 얇은 어댑터 — 공유 라이브러리(@ondol/front-lib)로 위임 (D-111).
// 위키 문서는 wiki:read 스코프로 읽는다(게시판형과 다른 스코프). base 만 env 로 덮어쓴다.
import { createOndolClient, tokensToCss as _tokensToCss } from "@ondol/front-lib";

const cms = createOndolClient({
  tag: "wiki",
  scope: "wiki:read search:read",
  base: process.env.CMS_BASE_URL || "http://127.0.0.1:3005",
  clientId: "wiki-headless",
  clientSecret: "wiki-headless-demo-secret",
});

export const getSite = () => cms.getSite();
export const getWikiPages = (q?: string) => cms.getWikiPages(q);
export const getWikiPage = (title: string) => cms.getWikiPage(title);
export const search = (q: string) => cms.search(q);
export const tokensToCss = _tokensToCss;

export type { SiteData, WikiRow, WikiList, WikiPage, MenuNode, SearchResult } from "@ondol/front-lib";
