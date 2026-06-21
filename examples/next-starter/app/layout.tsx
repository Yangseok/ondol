// 루트 레이아웃 — rBoard /api/site의 디자인 토큰을 CSS 변수로 주입하고 메뉴를 렌더 (D-066 P3)
import { getSite, tokensToCss } from "../lib/rboard";

export default async function RootLayout({ children }: { children: React.ReactNode }) {
  const data = await getSite();
  return (
    <html lang="ko">
      <head>
        <title>{data.site.name}</title>
        <meta name="description" content={data.site.description} />
        {/* 테마 디자인 토큰 → CSS 변수 (서버 테마와 동일한 색·폰트) */}
        <style>{`:root { ${tokensToCss(data.tokens)} }`}</style>
      </head>
      <body>
        <header>
          <a href="/"><strong>{data.site.name}</strong></a>
          <nav>
            {data.menus.map((m) => (
              <a key={m.id} href={m.url} style={{ marginLeft: 12 }}>{m.title}</a>
            ))}
          </nav>
        </header>
        <main>{children}</main>
        <footer>{data.site.footer}</footer>
      </body>
    </html>
  );
}
