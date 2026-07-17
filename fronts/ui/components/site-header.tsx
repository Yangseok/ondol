import type { ReactNode } from "react";
import { cn } from "../lib/cn";

/** 다국어 배지 (ko·en·ja — 전 유형 공통 표기. 실배선은 백로그) */
export function LangBadges({ className }: { className?: string }) {
  return (
    <span
      className={cn("ml-auto flex items-center gap-1 font-mono text-[11px]", className)}
      title="다국어(ko·en·ja) — 전 유형 공통"
    >
      <b className="rounded bg-primary px-1.5 py-0.5 font-bold text-white">KO</b>
      <i className="rounded border border-line px-1.5 py-0.5 not-italic text-muted">EN</i>
      <i className="rounded border border-line px-1.5 py-0.5 not-italic text-muted">JA</i>
    </span>
  );
}

export interface SiteHeaderProps {
  brand: ReactNode;
  /** 브랜드 옆에 붙는 내비/검색 등 */
  children?: ReactNode;
  /** true면 스크롤 시 상단 고정 + 블러 */
  sticky?: boolean;
  className?: string;
  innerClassName?: string;
}

/** 공통 사이트 헤더 셸 — 유형별 프런트가 브랜드/메뉴만 끼워 넣는다 */
export function SiteHeader({ brand, children, sticky, className, innerClassName }: SiteHeaderProps) {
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
        <LangBadges />
      </div>
    </header>
  );
}
