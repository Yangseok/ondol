import { getBooks } from "@/lib/api";

export const revalidate = 60;

export default async function Home() {
  let books;
  try {
    books = (await getBooks()).data;
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        백엔드에서 서가를 불러오지 못했습니다. studio 백엔드(:3010)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section>
      <h1 className="font-serif text-[26px] font-bold tracking-tight">서재</h1>
      <p className="mt-1 text-sm text-muted">발행된 책 · 헤드리스(Next.js) 렌더</p>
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
              {b.genre} · {b.readable}개 절
            </div>
          </a>
        ))}
      </div>
    </section>
  );
}
