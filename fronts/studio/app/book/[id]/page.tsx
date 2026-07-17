import { getBook } from "@/lib/api";

export const revalidate = 60;

export default async function BookPage({ params }: { params: { id: string } }) {
  let book;
  try {
    book = await getBook(params.id);
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        책을 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  const { data: b, nodes } = book;
  return (
    <section className="grid items-start gap-9 md:grid-cols-[200px_1fr]">
      <div className="aspect-[3/4] rounded-xl bg-gradient-to-br from-[#7a4a1e] to-primary shadow-[0_16px_34px_-16px_rgba(90,50,10,.5)] max-md:mx-auto max-md:w-44" />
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
          ← 서재로
        </a>
      </div>
    </section>
  );
}
