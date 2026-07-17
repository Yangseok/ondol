import "./globals.css";
import type { ReactNode } from "react";
import { SiteHeader } from "@ondol/front-ui";
import { getSite, tokensToCss } from "@/lib/api";

export const metadata = {
  title: "예매 — Ondol 헤드리스",
  description: "공연·경기 예매(좌석) — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  let css = "";
  let name = "예매";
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
          sticky
          brand={
            <a href="/" className="text-lg font-extrabold tracking-tight text-primary">
              🎟 {name}
            </a>
          }
          innerClassName="max-w-4xl"
        />
        <main className="mx-auto max-w-4xl px-5 py-5">{children}</main>
        <footer className="mx-auto max-w-4xl border-t border-line px-5 py-4 text-xs text-muted">
          헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111/D-112)
        </footer>
      </body>
    </html>
  );
}
