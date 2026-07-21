// 공용 라우트 바운더리 상태 (D-125) — 각 앱의 not-found.tsx / error.tsx / loading.tsx 가
// 얇게 감싼다. 문구는 3언어 내장(앱 사전 무의존 — 바운더리는 앱 컨텍스트 밖에서도 뜬다).
// Lang은 front-lib과 동형이지만, ui 패키지가 lib에 의존하지 않도록 로컬 선언한다.
type Lang = "ko" | "en" | "ja";

const DICT = {
  ko: {
    nf_title: "페이지를 찾을 수 없습니다",
    nf_desc: "주소가 잘못됐거나 삭제된 페이지입니다.",
    err_title: "문제가 발생했습니다",
    err_desc: "일시적인 오류일 수 있습니다. 다시 시도해 주세요.",
    retry: "다시 시도",
    home: "홈으로",
  },
  en: {
    nf_title: "Page not found",
    nf_desc: "The address is wrong or the page has been removed.",
    err_title: "Something went wrong",
    err_desc: "This may be temporary. Please try again.",
    retry: "Try again",
    home: "Go home",
  },
  ja: {
    nf_title: "ページが見つかりません",
    nf_desc: "アドレスが間違っているか、削除されたページです。",
    err_title: "問題が発生しました",
    err_desc: "一時的なエラーの可能性があります。再試行してください。",
    retry: "再試行",
    home: "ホームへ",
  },
} as const;

const homeBtn =
  "rounded-xl border border-line px-5 py-2 text-sm text-muted transition-colors hover:border-primary hover:text-primary";

/** 404 상태 — 서버 컴포넌트 안전 (각 앱 not-found.tsx 에서 사용) */
export function NotFoundState({ lang = "ko" }: { lang?: Lang }) {
  const d = DICT[lang];
  return (
    <div className="mx-auto max-w-md py-20 text-center">
      <div className="text-5xl font-black tracking-tight text-primary/30">404</div>
      <h1 className="mt-3 text-lg font-extrabold tracking-tight">{d.nf_title}</h1>
      <p className="mt-1.5 text-sm text-muted">{d.nf_desc}</p>
      <div className="mt-6">
        <a href="/" className={homeBtn}>
          {d.home}
        </a>
      </div>
    </div>
  );
}

/** 오류 상태 — 각 앱 error.tsx("use client")에서 reset 콜백과 함께 사용 */
export function ErrorState({
  lang = "ko",
  detail,
  onRetry,
}: {
  lang?: Lang;
  detail?: string;
  onRetry?: () => void;
}) {
  const d = DICT[lang];
  return (
    <div className="mx-auto max-w-md py-20 text-center">
      <div className="text-5xl">⚠️</div>
      <h1 className="mt-3 text-lg font-extrabold tracking-tight">{d.err_title}</h1>
      <p className="mt-1.5 text-sm text-muted">{d.err_desc}</p>
      {detail && <p className="mt-2 break-all text-xs text-muted/70">{detail}</p>}
      <div className="mt-6 flex justify-center gap-2">
        {onRetry && (
          <button
            type="button"
            onClick={onRetry}
            className="rounded-xl bg-primary px-5 py-2 text-sm font-bold text-white transition-opacity hover:opacity-90"
          >
            {d.retry}
          </button>
        )}
        <a href="/" className={homeBtn}>
          {d.home}
        </a>
      </div>
    </div>
  );
}

/** 로딩 상태 — 각 앱 loading.tsx 에서 사용 (문구 없는 스피너, i18n 무의존) */
export function LoadingState() {
  return (
    <div className="flex justify-center py-24" role="status" aria-label="loading">
      <span className="h-8 w-8 animate-spin rounded-full border-[3px] border-line border-t-primary" />
    </div>
  );
}
