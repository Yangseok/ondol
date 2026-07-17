// reserve 프런트의 얇은 어댑터 — 공유 라이브러리(@ondol/front-lib)로 위임 (D-111/D-112).
// 회차·좌석 가용성은 reserve:read 스코프로 읽는다(공개 읽기 API). 예매 트랜잭션은 서버 flow.
import { createOndolClient, tokensToCss as _tokensToCss } from "@ondol/front-lib";

const cms = createOndolClient({
  tag: "reserve",
  scope: "reserve:read",
  base: process.env.CMS_BASE_URL || "http://127.0.0.1:3009",
  clientId: "reserve-headless",
  clientSecret: "reserve-headless-demo-secret",
});

export const getSite = () => cms.getSite();
export const getEvents = (params?: { q?: string; date?: string; guests?: number }) =>
  cms.getEvents(params);
export const getSeats = (id: string | number) => cms.getSeats(id);
export const getDays = (id: string | number, from?: string, to?: string) => cms.getDays(id, from, to);
export const assetUrl = (path: string) => cms.assetUrl(path);
export const tokensToCss = _tokensToCss;
export const bookingUrl = () => process.env.BOOKING_URL || "http://127.0.0.1:3009";

export type { SiteData, ReserveEvent, EventList, SeatRow, SeatList, StayDay, StayDays } from "@ondol/front-lib";
