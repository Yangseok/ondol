import { getBook } from "@/lib/api";

export const revalidate = 60;

export default async function BookPage({ params }: { params: { id: string } }) {
  let book;
  try {
    book = await getBook(params.id);
  } catch (e) {
    return (
      <div className="err">
        책을 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  const { data: b, nodes } = book;
  return (
    <section className="coverwrap">
      <div className="coverart" />
      <div className="bookinfo">
        <h1>{b.title}</h1>
        {b.logline && <p className="logline">{b.logline}</p>}
        <ul className="toc">
          {nodes.map((n) =>
            n.kind === "section" ? (
              <li key={n.id}>
                {n.has_content ? (
                  <a className="sec" href={`/book/${b.id}/${n.id}`}>
                    {n.title}
                  </a>
                ) : (
                  <span className="sec dim">{n.title}</span>
                )}
              </li>
            ) : (
              <li className="ch" key={n.id}>
                {n.title}
              </li>
            ),
          )}
        </ul>
        <a className="back" href="/">
          ← 서재로
        </a>
      </div>
    </section>
  );
}
