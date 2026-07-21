import { cn } from "../lib/cn";

export interface PagerProps {
  /** 현재 페이지 (1부터) */
  page: number;
  perPage: number;
  /** 전체 건수 — 코어 목록 API의 page.total. 없으면(위키) 이전/다음만 */
  total?: number;
  /** total 미제공 시 다음 페이지 존재 여부 (예: rows.length === perPage) */
  hasMore?: boolean;
  /** 페이지 번호 → 링크 URL (필터 쿼리 보존은 호출측 책임) */
  href: (page: number) => string;
  className?: string;
}

/** 목록 페이지네이션 (D-125) — 링크만 쓰는 서버 컴포넌트 안전 페이저.
 *  코어 목록 API의 `page: { page, per_page, total }`을 그대로 소비한다.
 *  한 페이지뿐이면 렌더하지 않는다. 문구 없이 번호·화살표만 써서 i18n 무의존. */
export function Pager({ page, perPage, total, hasMore, href, className }: PagerProps) {
  const last = total !== undefined ? Math.max(1, Math.ceil(total / Math.max(1, perPage))) : undefined;
  const hasNext = last !== undefined ? page < last : !!hasMore;
  if (page <= 1 && !hasNext) return null;

  // 번호 창: 현재 ±2 (total 있을 때만)
  const nums: number[] = [];
  if (last !== undefined) {
    const from = Math.max(1, Math.min(page - 2, last - 4));
    const to = Math.min(last, from + 4);
    for (let n = from; n <= to; n++) nums.push(n);
  }

  const item =
    "inline-flex h-8 min-w-8 items-center justify-center rounded-lg border px-2 text-[13px] transition-colors";
  const idle = "border-line text-muted hover:border-primary hover:text-primary";
  const active = "border-primary bg-primary font-bold text-white";

  return (
    <nav className={cn("mt-5 flex items-center justify-center gap-1.5", className)} aria-label="pagination">
      {page > 1 && (
        <a href={href(page - 1)} rel="prev" aria-label="previous page" className={cn(item, idle)}>
          ←
        </a>
      )}
      {nums.map((n) =>
        n === page ? (
          <span key={n} aria-current="page" className={cn(item, active)}>
            {n}
          </span>
        ) : (
          <a key={n} href={href(n)} className={cn(item, idle)}>
            {n}
          </a>
        ),
      )}
      {last === undefined && <span className={cn(item, active)}>{page}</span>}
      {hasNext && (
        <a href={href(page + 1)} rel="next" aria-label="next page" className={cn(item, idle)}>
          →
        </a>
      )}
    </nav>
  );
}
