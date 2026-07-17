import "./globals.css";
import type { ReactNode } from "react";
import { Badge, SiteHeader } from "@ondol/front-ui";
import { getSite, tokensToCss } from "@/lib/api";

export const metadata = {
  title: "매물 — Ondol 헤드리스",
  description: "부동산 매물 보드 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  let css = "";
  let name = "방콕";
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
              {name}
            </a>
          }
        >
          <span className="flex gap-1.5">
            <Badge variant="default">전세</Badge>
            <Badge variant="outline" className="bg-paper">
              월세
            </Badge>
            <Badge variant="outline" className="bg-paper">
              매매
            </Badge>
          </span>
        </SiteHeader>
        <main className="mx-auto max-w-page px-5 py-5">{children}</main>
        <footer className="mx-auto max-w-page border-t border-line px-5 py-4 text-xs text-muted">
          헤드리스(Next.js) · 트랙 B · Ondol 파생 포트폴리오 (D-111)
        </footer>
      </body>
    </html>
  );
}
