import { cookies } from "next/headers";
import { NotFoundState } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";

// 공용 404 바운더리 (D-125) — 스타일된 not-found (기본 Next 404 대체)
export default function NotFound() {
  return <NotFoundState lang={pickLang(cookies().get("lang")?.value)} />;
}
