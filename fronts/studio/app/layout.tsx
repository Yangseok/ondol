import "./globals.css";
import type { ReactNode } from "react";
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
        <header className="hd">
          <div className="hd-in">
            <a className="brand" href="/">
              {name}
            </a>
            <span className="langs" title="다국어(ko·en·ja) — 전 유형 공통">
              <b>KO</b>
              <i>EN</i>
              <i>JA</i>
            </span>
          </div>
        </header>
        <main className="wrap">{children}</main>
        <footer className="ft">헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111/D-112)</footer>
      </body>
    </html>
  );
}
