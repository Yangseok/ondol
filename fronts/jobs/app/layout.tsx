import "./globals.css";
import type { ReactNode } from "react";
import { SiteHeader } from "@ondol/front-ui";
import { getSite, tokensToCss } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const metadata = {
  title: { default: "채용 — Ondol 헤드리스", template: "%s · 채용" },
  description: "구인구직 채용 보드 — 헤드리스(Next.js) 트랙 B",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let css = "";
  let name = "잡스";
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
          innerClassName="max-w-3xl"
        >
          <nav className="flex gap-3 text-[13px] text-muted max-sm:hidden">
            {menus.slice(0, 4).map((m) => (
              <a key={m.id} href={m.url} className="hover:text-primary">
                {m.title}
              </a>
            ))}
          </nav>
          {/* 목적지가 없는 장식용 CTA다 (D-166). `href="#"` 앵커는 스크린리더에 링크로
              알려지지만 어디로도 가지 않는다 — 없는 주소를 지어내는 대신 의미에 맞는
              요소로 바꾼다. 서버 flow 핸드오프(D-121)가 이 자리에 붙으면 링크로 되돌린다. */}
          <button
            type="button"
            className="rounded-full bg-primary px-3.5 py-1.5 text-xs font-bold text-white"
          >
            {tr.resume}
          </button>
        </SiteHeader>
        <main className="mx-auto max-w-3xl px-5 py-5">{children}</main>
        <footer className="mx-auto max-w-3xl border-t border-line px-5 py-4 text-xs text-muted">
          {tr.footer}
        </footer>
      </body>
    </html>
  );
}
