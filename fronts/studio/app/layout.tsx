import "./globals.css";
import type { ReactNode } from "react";
import { SiteHeader } from "@ondol/front-ui";
import { getSite, tokensToCss } from "@/lib/api";

export const metadata = {
  title: "서재 — Ondol 헤드리스",
  description: "AI 집필·출판 리더 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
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
    <html lang="ko">
      <head>
        <style dangerouslySetInnerHTML={{ __html: `:root{ ${css} }` }} />
      </head>
      <body>
        <SiteHeader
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
          헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111/D-112)
        </footer>
      </body>
    </html>
  );
}
