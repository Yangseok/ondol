// 언어 전환 (D-111 §6) — 쿠키를 굽고 이전 페이지로 복귀. 공유 lib에 위임.
import { langRedirect } from "@ondol/front-lib";

export function GET(req: Request, { params }: { params: { code: string } }) {
  return langRedirect(req, params.code);
}
