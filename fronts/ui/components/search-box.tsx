import { cn } from "../lib/cn";

// 통합검색 UI (D-126) — 링크/폼만 쓰는 서버 컴포넌트 안전 프리미티브.
// 문구는 3언어 내장(바운더리와 동일 정책 — 앱 사전 무의존).
type Lang = "ko" | "en" | "ja";

const DICT = {
  ko: {
    ph: "검색어를 입력하세요",
    submit: "검색",
    posts: "게시글",
    wiki: "위키",
    empty: "검색어를 입력하면 결과가 여기에 표시됩니다.",
    none: "검색 결과가 없습니다.",
    result_for: "검색 결과",
  },
  en: {
    ph: "Enter a search term",
    submit: "Search",
    posts: "Posts",
    wiki: "Wiki",
    empty: "Results will appear here once you enter a query.",
    none: "No results found.",
    result_for: "Results for",
  },
  ja: {
    ph: "検索語を入力してください",
    submit: "検索",
    posts: "投稿",
    wiki: "ウィキ",
    empty: "検索語を入力すると結果がここに表示されます。",
    none: "検索結果がありません。",
    result_for: "検索結果",
  },
} as const;

/** 검색 폼 — GET /search?q= 로 제출(서버 렌더). 헤더/검색 페이지가 공유. */
export function SearchForm({
  lang = "ko",
  defaultValue = "",
  action = "/search",
  className,
  compact,
}: {
  lang?: Lang;
  defaultValue?: string;
  action?: string;
  className?: string;
  compact?: boolean;
}) {
  const d = DICT[lang];
  return (
    <form action={action} method="get" role="search" className={cn("flex gap-2", className)}>
      <input
        type="search"
        name="q"
        defaultValue={defaultValue}
        placeholder={d.ph}
        aria-label={d.submit}
        className={cn(
          "min-w-0 flex-1 rounded-full border border-line bg-canvas outline-none transition-colors focus:border-primary",
          compact ? "w-44 px-3.5 py-1.5 text-xs" : "px-4 py-2 text-sm",
        )}
      />
      {!compact && (
        <button
          type="submit"
          className="rounded-full bg-primary px-5 py-2 text-sm font-bold text-white transition-opacity hover:opacity-90"
        >
          {d.submit}
        </button>
      )}
    </form>
  );
}

export interface SearchResultsProps {
  lang?: Lang;
  /** 질의어 (빈 문자열이면 안내만) */
  q: string;
  posts: { id: number; title: string; board_slug: string }[];
  wiki: { title: string }[];
  /** 위키 문서 링크 빌더 — wiki 프런트만 제공. 없으면 위키 섹션 숨김 */
  wikiHref?: (title: string) => string;
  /** 게시글 링크 빌더 — 기본 /post/{id} */
  postHref?: (hit: { id: number; board_slug: string }) => string;
}

/** 검색 결과 목록 (D-126) — 게시글 + 위키 섹션. 서버 컴포넌트 안전(링크만). */
export function SearchResults({
  lang = "ko",
  q,
  posts,
  wiki,
  wikiHref,
  postHref = (h) => `/post/${h.id}`,
}: SearchResultsProps) {
  const d = DICT[lang];
  if (!q.trim()) return <p className="py-10 text-center text-sm text-muted">{d.empty}</p>;

  const showWiki = !!wikiHref;
  const total = posts.length + (showWiki ? wiki.length : 0);
  if (total === 0) {
    return (
      <p className="py-10 text-center text-sm text-muted">
        {d.none} <span className="text-ink/70">“{q}”</span>
      </p>
    );
  }

  const link = "block rounded-lg border border-line px-3.5 py-2.5 text-[14px] hover:border-primary hover:text-primary";
  return (
    <div className="flex flex-col gap-6">
      {posts.length > 0 && (
        <section>
          <h2 className="mb-2 text-xs font-extrabold uppercase tracking-widest text-muted">
            {d.posts} <span className="text-primary">{posts.length}</span>
          </h2>
          <ul className="flex flex-col gap-1.5">
            {posts.map((p) => (
              <li key={p.id}>
                <a href={postHref(p)} className={link}>
                  {p.title}
                </a>
              </li>
            ))}
          </ul>
        </section>
      )}
      {showWiki && wiki.length > 0 && (
        <section>
          <h2 className="mb-2 text-xs font-extrabold uppercase tracking-widest text-muted">
            {d.wiki} <span className="text-primary">{wiki.length}</span>
          </h2>
          <ul className="flex flex-col gap-1.5">
            {wiki.map((w) => (
              <li key={w.title}>
                <a href={wikiHref!(w.title)} className={link}>
                  {w.title}
                </a>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

/** 검색 페이지 제목용 — "검색 결과" 라벨 노출 */
export function searchLabel(lang: Lang = "ko"): string {
  return DICT[lang].result_for;
}
