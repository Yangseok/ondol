import { assetUrl, getBook } from "@/lib/api";
import { cookies } from "next/headers";
import type { Metadata } from "next";
import { pickLang, type Lang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

// 동적 SEO 메타 (D-125) — 책 제목 + 로그라인
export async function generateMetadata({ params }: { params: { id: string } }): Promise<Metadata> {
  try {
    const { data } = await getBook(params.id);
    return {
      title: data.title,
      description: data.logline,
      openGraph: { title: data.title, description: data.logline, type: "book" },
    };
  } catch {
    return {};
  }
}

export default async function BookPage({ params }: { params: { id: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let book;
  try {
    book = await getBook(params.id);
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        {tr.err_book}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  const { data: b, nodes } = book;
  return (
    <section className="grid items-start gap-9 md:grid-cols-[200px_1fr]">
      <div
        className="aspect-[3/4] rounded-xl bg-[#7a4a1e] bg-cover bg-center shadow-[0_16px_34px_-16px_rgba(90,50,10,.5)] max-md:mx-auto max-md:w-44"
        style={{ backgroundImage: `url(${assetUrl("/themes/studio/assets/photos/cover.webp")})` }}
      />
      <div>
        <h1 className="font-serif text-[26px] font-bold tracking-tight">{b.title}</h1>
        {b.logline && <p className="mt-1.5 text-[15px] text-ink/60">{b.logline}</p>}
        <ul className="mt-5">
          {nodes.map((n) =>
            n.kind === "section" ? (
              <li key={n.id}>
                {n.has_content ? (
                  <a
                    href={`/book/${b.id}/${n.id}`}
                    className="block rounded-lg px-3 py-2 text-[15px] text-ink/75 hover:bg-primary-soft hover:text-primary-dark"
                  >
                    {n.title}
                  </a>
                ) : (
                  <span className="block px-3 py-2 text-[15px] text-muted/50">{n.title}</span>
                )}
              </li>
            ) : (
              <li
                key={n.id}
                className="mb-1 mt-4 px-1 font-serif text-[15px] font-bold text-ink first:mt-0"
              >
                {n.title}
              </li>
            ),
          )}
        </ul>
        <a href="/" className="mt-6 inline-block text-sm text-muted hover:text-primary-dark">
          {tr.to_shelf}
        </a>
      </div>
    </section>
  );
}
