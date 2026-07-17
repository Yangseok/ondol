import { getBooks } from "@/lib/api";

export const revalidate = 60;

export default async function Home() {
  let books;
  try {
    books = (await getBooks()).data;
  } catch (e) {
    return (
      <div className="err">
        백엔드에서 서가를 불러오지 못했습니다. studio 백엔드(:3010)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section>
      <div className="head">
        <h1>서재</h1>
      </div>
      <div className="shelf">
        {books.map((b) => (
          <a className="book" href={`/book/${b.id}`} key={b.id}>
            <div className="cover">
              <span className="ct">{b.title}</span>
            </div>
            <div className="bt">{b.title}</div>
            <div className="bm">
              {b.genre} · {b.readable}개 절
            </div>
          </a>
        ))}
      </div>
    </section>
  );
}
