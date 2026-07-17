import { getBooks } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang, type Lang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

export default async function Home() {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let books;
  try {
    books = (await getBooks()).data;
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        {tr.err_shelf}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section>
      <h1 className="font-serif text-[26px] font-bold tracking-tight">{tr.shelf}</h1>
      <p className="mt-1 text-sm text-muted">{tr.shelf_sub}</p>
      <div className="mt-6 grid grid-cols-2 gap-7 sm:grid-cols-3 lg:grid-cols-5">
        {books.map((b) => (
          <a key={b.id} href={`/book/${b.id}`} className="group">
            <div className="flex aspect-[3/4] items-end rounded-lg bg-gradient-to-br from-[#7a4a1e] to-primary p-3.5 shadow-[0_12px_26px_-14px_rgba(90,50,10,.5)] transition-transform group-hover:-translate-y-1.5">
              <span className="font-serif text-[15px] font-bold leading-snug text-white">
                {b.title}
              </span>
            </div>
            <div className="mt-2.5 font-serif text-[15px] font-bold tracking-tight">{b.title}</div>
            <div className="text-xs text-muted">
              {b.genre} · {tr.sections(b.readable)}
            </div>
          </a>
        ))}
      </div>
    </section>
  );
}
