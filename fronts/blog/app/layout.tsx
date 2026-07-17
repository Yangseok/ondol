import "./globals.css";
import type { ReactNode } from "react";
import { SiteHeader } from "@ondol/front-ui";
import { getSite, tokensToCss } from "@/lib/api";

export const metadata = {
  title: "로그 — Ondol 헤드리스",
  description: "에디토리얼 블로그 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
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
    <html lang="ko">
      <head>
        <style dangerouslySetInnerHTML={{ __html: `:root{ ${css} }` }} />
      </head>
      <body>
        <SiteHeader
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
        </SiteHeader>
        <main className="mx-auto max-w-2xl px-5 py-2">{children}</main>
        <footer className="mx-auto max-w-2xl border-t border-line px-5 py-4 text-xs text-muted">
          헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)
        </footer>
      </body>
    </html>
  );
}
