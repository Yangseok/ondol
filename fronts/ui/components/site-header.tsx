import type { ReactNode } from "react";
import { cn } from "../lib/cn";

const LANGS = ["ko", "en", "ja"] as const;

/** 기능형 언어 스위처 (D-111 §6) — /lang/{code} 라우트로 쿠키를 굽고 복귀한다. */
export function LangBadges({ lang = "ko", className }: { lang?: string; className?: string }) {
  return (
    <span
      className={cn("ml-auto flex items-center gap-1 font-mono text-[11px]", className)}
      aria-label="Language"
    >
      {LANGS.map((l) =>
        l === lang ? (
          <b key={l} className="rounded bg-primary px-1.5 py-0.5 font-bold uppercase text-white">
            {l}
          </b>
        ) : (
          <a
            key={l}
            href={`/lang/${l}`}
            className="rounded border border-line px-1.5 py-0.5 uppercase text-muted hover:border-primary hover:text-primary"
          >
            {l}
          </a>
        ),
      )}
    </span>
  );
}

export interface SiteHeaderProps {
  brand: ReactNode;
  /** 브랜드 옆에 붙는 내비/검색 등 */
  children?: ReactNode;
  /** true면 스크롤 시 상단 고정 + 블러 */
  sticky?: boolean;
  /** 현재 언어 — 스위처 활성 표시 */
  lang?: string;
  className?: string;
  innerClassName?: string;
}

/** 공통 사이트 헤더 셸 — 유형별 프런트가 브랜드/메뉴만 끼워 넣는다 */
export function SiteHeader({
  brand,
  children,
  sticky,
  lang,
  className,
  innerClassName,
}: SiteHeaderProps) {
  return (
    <header
      className={cn(
        "border-b border-line bg-paper/90",
        sticky && "sticky top-0 z-10 backdrop-blur",
        className,
      )}
    >
      <div
        className={cn(
          "mx-auto flex max-w-page items-center gap-4 px-5 py-3.5",
          innerClassName,
        )}
      >
        {brand}
        {children}
        <LangBadges lang={lang} />
      </div>
    </header>
  );
}
