import "./globals.css";
import type { ReactNode } from "react";
import { SiteHeader } from "@ondol/front-ui";
import { getSite, tokensToCss } from "@/lib/api";

export const metadata = {
  title: "Store — Ondol 헤드리스",
  description: "미니멀 커머스 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  let css = "";
  let name = "STOREHOUSE";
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
          sticky
          brand={
            <a href="/" className="text-[19px] font-extrabold tracking-[-.03em]">
              {name}
            </a>
          }
        >
          <nav className="ml-1 flex gap-3.5 text-[13px] text-muted max-sm:hidden">
            {menus.slice(0, 4).map((m) => (
              <a key={m.id} href={m.url} className="hover:text-ink">
                {m.title}
              </a>
            ))}
          </nav>
          <span className="rounded-full border border-line px-3.5 py-1.5 text-[13px]">
            🛒 장바구니
          </span>
        </SiteHeader>
        <main className="mx-auto max-w-page px-5 pb-10">{children}</main>
        <footer className="mx-auto max-w-page border-t border-line px-5 py-4 text-xs text-muted">
          헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)
        </footer>
      </body>
    </html>
  );
}
