import { getPosts, getPost } from "@/lib/api";

export const revalidate = 60;

function ymd(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}.${String(d.getMonth() + 1).padStart(2, "0")}.${String(d.getDate()).padStart(2, "0")}`;
}

interface Item {
  id: number;
  title: string;
  author: string;
  created_at: string;
  excerpt: string;
}

export default async function Home() {
  let items: Item[];
  try {
    const rows = (await getPosts("feature")).data;
    // 리스트 API엔 요약이 없어 상세 본문 앞부분을 발췌로 쓴다(데모 규모라 N+1 허용).
    items = await Promise.all(
      rows.map(async (p) => {
        let excerpt = "";
        try {
          const d = await getPost(p.id);
          excerpt = d.data.content.replace(/\s+/g, " ").trim().slice(0, 120);
        } catch {
          /* 발췌 없으면 제목만 */
        }
        return { id: p.id, title: p.title, author: p.author, created_at: p.created_at, excerpt };
      }),
    );
  } catch (e) {
    return (
      <div className="err">
        백엔드에서 기사를 불러오지 못했습니다. magazine 백엔드(:3004)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }

  const [cover, ...rest] = items;
  return (
    <section>
      <header className="masthead">
        <h1>피처</h1>
        <p>테크·컬처·인터뷰를 다루는 편집 매거진 · 헤드리스(Next.js) 렌더</p>
        <div className="rule" />
      </header>

      {cover && (
        <a className="cover" href={`/post/${cover.id}`}>
          <h2 className="cover-title">{cover.title}</h2>
          {cover.excerpt && <p className="cover-excerpt">{cover.excerpt}…</p>}
          <span className="byline">
            {cover.author} · {ymd(cover.created_at)}
          </span>
        </a>
      )}

      <div className="grid">
        {rest.map((p) => (
          <article className="card" key={p.id}>
            <a href={`/post/${p.id}`}>
              <div className="ph" />
              <h3 className="card-title">{p.title}</h3>
              {p.excerpt && <p className="card-excerpt">{p.excerpt}…</p>}
              <span className="byline">{p.author}</span>
            </a>
          </article>
        ))}
      </div>
    </section>
  );
}
