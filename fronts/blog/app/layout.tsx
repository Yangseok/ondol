import "./globals.css";
import type { ReactNode } from "react";
import { SiteHeader, SearchForm } from "@ondol/front-ui";
import { getSite, tokensToCss } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const metadata = {
  title: { default: "로그 — Ondol 헤드리스", template: "%s · 로그" },
  description: "에디토리얼 블로그 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let css = "";
  let name = "로그";
  let menus: { id: number; title: string; url: string }[] = [];
  try {
    const site = await getSite();
    css = tokensToCss(site.tokens);
    name = site.site.name || name;
    menus = site.menus;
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
          lang={lang}
          brand={
            <a href="/" className="font-serif text-xl font-extrabold tracking-tight">
              {name}
            </a>
          }
          innerClassName="max-w-2xl"
        >
          <nav className="flex gap-3 text-[13px] text-muted max-sm:hidden">
            {menus.slice(0, 4).map((m) => (
              <a key={m.id} href={m.url} className="hover:text-primary">
                {m.title}
              </a>
            ))}
          </nav>
          {/* 통합검색 (D-126) */}
          <SearchForm lang={lang} action="/search" compact className="ml-auto max-md:hidden" />
        </SiteHeader>
        <main className="mx-auto max-w-2xl px-5 py-2">{children}</main>
        <footer className="mx-auto max-w-2xl border-t border-line px-5 py-4 text-xs text-muted">
          {tr.footer}
        </footer>
      </body>
    </html>
  );
}
