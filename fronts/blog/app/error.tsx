"use client";

import { ErrorState } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";

// 공용 오류 바운더리 (D-125) — 렌더 중 미처리 예외의 마지막 안전망.
// 클라이언트 컴포넌트라 쿠키는 document에서 읽는다(오류 화면은 클라이언트 렌더).
export default function Error({ error, reset }: { error: Error; reset: () => void }) {
  const lang = pickLang(
    typeof document !== "undefined"
      ? /(?:^|;\s*)lang=([a-z]+)/.exec(document.cookie)?.[1]
      : undefined,
  );
  return <ErrorState lang={lang} detail={error?.message} onRetry={reset} />;
}
