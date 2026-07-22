import "./globals.css";
import type { ReactNode } from "react";
import { SiteHeader, SearchForm } from "@ondol/front-ui";
import { getSite, getWikiPages, tokensToCss } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const metadata = {
  title: { default: "Docs — Ondol 헤드리스", template: "%s · Docs" },
  description: "Notion·Nextra형 위키/지식베이스 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let css = "";
  let brand = "Docs";
  let pages: { title: string }[] = [];
  try {
    const [site, list] = await Promise.all([getSite(), getWikiPages()]);
    css = tokensToCss(site.tokens);
    brand = site.site.name || brand;
    pages = list.data;
  } catch {
    // 백엔드 미기동 폴백
  }
  return (
    <html lang={lang}>
      <head>
        <style dangerouslySetInnerHTML={{ __html: `:root{ ${css} }` }} />
      </head>
      <body>
        <SiteHeader
          sticky
          lang={lang}
          brand={
            <a href="/" className="text-[17px] font-extrabold tracking-tight text-primary">
              📚 {brand}
            </a>
          }
        >
          {/* 통합검색 (D-126) — 가짜 ⌘K 배지를 동작하는 검색 폼으로 교체 */}
          <SearchForm lang={lang} action="/search" compact className="ml-1 max-md:hidden" />
        </SiteHeader>
        <div className="mx-auto grid max-w-page items-start gap-9 px-5 py-6 md:grid-cols-[230px_1fr]">
          <nav className="sticky top-[70px] max-md:static max-md:border-b max-md:border-line max-md:pb-4">
            <h3 className="mb-2.5 text-[11px] font-bold uppercase tracking-[.1em] text-muted">
              {tr.docs}
            </h3>
            <ul className="flex flex-col gap-0.5">
              {pages.map((p) => (
                <li key={p.title}>
                  <a
                    href={`/doc/${encodeURIComponent(p.title)}`}
                    className="block rounded-lg px-2.5 py-1.5 text-sm text-ink/75 hover:bg-primary-soft hover:text-primary-dark"
                  >
                    {p.title}
                  </a>
                </li>
              ))}
            </ul>
            {/* 최근 변경 (D-130) */}
            <a
              href="/recent"
              className="mt-3 block border-t border-line px-2.5 pt-3 text-[13px] font-semibold text-muted hover:text-primary"
            >
              {tr.recent} →
            </a>
          </nav>
          <main className="min-w-0">{children}</main>
        </div>
        <footer className="mx-auto max-w-page border-t border-line px-5 py-4 text-xs text-muted">
          {tr.footer}
        </footer>
      </body>
    </html>
  );
}
