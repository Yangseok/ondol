// studio 프런트의 얇은 어댑터 — 공유 라이브러리(@ondol/front-lib)로 위임 (D-111/D-112).
// 책 서가·본문은 book:read 스코프로 읽는다(공개 읽기 API, D-108 2단계).
import { createOndolClient, tokensToCss as _tokensToCss } from "@ondol/front-lib";

const cms = createOndolClient({
  tag: "studio",
  scope: "book:read",
  base: process.env.CMS_BASE_URL || "http://127.0.0.1:3010",
  clientId: "studio-headless",
  clientSecret: "studio-headless-demo-secret",
});

export const getSite = () => cms.getSite();
export const getBooks = () => cms.getBooks();
export const getBook = (id: string | number) => cms.getBook(id);
export const getBookNode = (id: string | number, node: string | number) => cms.getBookNode(id, node);
export const assetUrl = (path: string) => cms.assetUrl(path);
export const tokensToCss = _tokensToCss;

export type { SiteData, BookRow, BookList, BookDetail, BookNodeRow, BookNodeContent } from "@ondol/front-lib";
