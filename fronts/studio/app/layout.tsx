import "./globals.css";
import type { ReactNode } from "react";
import { SiteHeader } from "@ondol/front-ui";
import { getSite, tokensToCss } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang, type Lang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const metadata = {
  title: { default: "서재 — Ondol 헤드리스", template: "%s · 서재" },
  description: "AI 집필·출판 리더 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let css = "";
  let name = "서재";
  try {
    const site = await getSite();
    css = tokensToCss(site.tokens);
    name = site.site.name || name;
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
            <a
              href="/"
              className="font-serif text-xl font-extrabold tracking-tight text-primary-dark"
            >
              {name}
            </a>
          }
          innerClassName="max-w-4xl"
        />
        <main className="mx-auto max-w-4xl px-5 py-6">{children}</main>
        <footer className="mx-auto max-w-4xl border-t border-line px-5 py-4 text-xs text-muted">
          {tr.footer}
        </footer>
      </body>
    </html>
  );
}
