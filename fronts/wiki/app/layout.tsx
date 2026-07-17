import "./globals.css";
import type { ReactNode } from "react";
import { SiteHeader } from "@ondol/front-ui";
import { getSite, getWikiPages, tokensToCss } from "@/lib/api";

export const metadata = {
  title: "Docs — Ondol 헤드리스",
  description: "Notion·Nextra형 위키/지식베이스 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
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
    <html lang="ko">
      <head>
        <style dangerouslySetInnerHTML={{ __html: `:root{ ${css} }` }} />
      </head>
      <body>
        <SiteHeader
          sticky
          brand={
            <a href="/" className="text-[17px] font-extrabold tracking-tight text-primary">
              📚 {brand}
            </a>
          }
        >
          <span className="ml-1 rounded-md border border-line px-2 py-1 font-mono text-[11px] text-muted">
            ⌘K 검색
          </span>
        </SiteHeader>
        <div className="mx-auto grid max-w-page items-start gap-9 px-5 py-6 md:grid-cols-[230px_1fr]">
          <nav className="sticky top-[70px] max-md:static max-md:border-b max-md:border-line max-md:pb-4">
            <h3 className="mb-2.5 text-[11px] font-bold uppercase tracking-[.1em] text-muted">
              문서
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
          </nav>
          <main className="min-w-0">{children}</main>
        </div>
        <footer className="mx-auto max-w-page border-t border-line px-5 py-4 text-xs text-muted">
          헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)
        </footer>
      </body>
    </html>
  );
}
