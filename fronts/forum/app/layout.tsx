import "./globals.css";
import type { ReactNode } from "react";
import { getSite, tokensToCss } from "@/lib/api";

export const metadata = {
  title: "Forum — Ondol 헤드리스",
  description: "Discourse형 모던 포럼 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  let css = "";
  let name = "Forum";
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
        <header className="hd">
          <div className="hd-in">
            <span className="brand">{name}</span>
            <nav className="menu">
              {menus.slice(0, 5).map((m) => (
                <a key={m.id} href={m.url}>
                  {m.title}
                </a>
              ))}
            </nav>
            <span className="langs" title="다국어(ko·en·ja) — 전 유형 공통">
              <b>KO</b>
              <i>EN</i>
              <i>JA</i>
            </span>
          </div>
        </header>
        <main className="wrap">{children}</main>
        <footer className="ft">헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)</footer>
      </body>
    </html>
  );
}
