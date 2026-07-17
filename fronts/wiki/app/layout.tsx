import "./globals.css";
import type { ReactNode } from "react";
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
        <header className="hd">
          <div className="hd-in">
            <span className="brand">📚 {brand}</span>
            <span className="kbd">⌘K 검색</span>
            <span className="langs" title="다국어(ko·en·ja) — 전 유형 공통">
              <b>KO</b>
              <i>EN</i>
              <i>JA</i>
            </span>
          </div>
        </header>
        <div className="docs">
          <nav className="side">
            <h3>문서</h3>
            <ul>
              {pages.map((p) => (
                <li key={p.title}>
                  <a href={`/doc/${encodeURIComponent(p.title)}`}>{p.title}</a>
                </li>
              ))}
            </ul>
          </nav>
          <main className="doc">{children}</main>
        </div>
        <footer className="ft">헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)</footer>
      </body>
    </html>
  );
}
