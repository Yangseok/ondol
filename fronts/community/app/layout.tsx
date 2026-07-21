import "./globals.css";
import type { ReactNode } from "react";
import { cookies } from "next/headers";
import { SiteHeader } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";
import { getSite, tokensToCss } from "@/lib/api";
import { t } from "@/lib/i18n";

export const metadata = {
  // 상세 페이지가 generateMetadata로 제목을 채우면 "%s · Community"로 조합 (D-125)
  title: { default: "Community — Ondol 헤드리스", template: "%s · Community" },
  description: "디시인사이드형 갤러리 커뮤니티 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let css = "";
  let name = "Community";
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
          sticky
          lang={lang}
          brand={
            <a href="/" className="text-lg font-extrabold tracking-tight text-primary">
              {name}
            </a>
          }
        >
          <nav className="flex gap-3 text-[13px] text-muted max-sm:hidden">
            {menus.slice(0, 5).map((m) => (
              <a key={m.id} href={m.url} className="hover:text-primary">
                {m.title}
              </a>
            ))}
          </nav>
          <form className="ml-2 max-md:hidden">
            <input
              type="search"
              placeholder={tr("search_ph")}
              className="w-44 rounded-full border border-line bg-canvas px-3.5 py-1.5 text-xs outline-none transition-colors focus:border-primary"
            />
          </form>
        </SiteHeader>
        <main className="mx-auto max-w-page px-5 py-4">{children}</main>
        <footer className="mx-auto max-w-page border-t border-line px-5 py-4 text-xs text-muted">
          {tr("footer")}
        </footer>
      </body>
    </html>
  );
}
