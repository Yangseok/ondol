// shop 프런트의 얇은 어댑터 — 공유 라이브러리(@ondol/front-lib)로 위임 (D-111).
// 상품은 shop:read 스코프로 읽는다. base 만 env 로 덮어쓴다.
import { createOndolClient, tokensToCss as _tokensToCss } from "@ondol/front-lib";

const cms = createOndolClient({
  tag: "shop",
  scope: "shop:read",
  base: process.env.CMS_BASE_URL || "http://127.0.0.1:3006",
  clientId: "shop-headless",
  clientSecret: "shop-headless-demo-secret",
});

export const getSite = () => cms.getSite();
export const getProducts = (q?: string) => cms.getProducts(q);
export const getProduct = (id: string | number) => cms.getProduct(id);
export const assetUrl = (path: string) => cms.assetUrl(path);
export const tokensToCss = _tokensToCss;

export type { SiteData, ProductRow, ProductList, ProductDetail, MenuNode } from "@ondol/front-lib";
