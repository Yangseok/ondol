import { getPosts } from "@/lib/api";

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
    // 목록 API가 summary를 제공(D-112 후속) — 상세 N+1 없이 발췌 렌더
    items = (await getPosts("feature")).data.map((p) => ({
      id: p.id,
      title: p.title,
      author: p.author,
      created_at: p.created_at,
      excerpt: p.summary.replace(/\s+/g, " ").trim().slice(0, 120),
    }));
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
