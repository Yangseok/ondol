import { getPosts, getPost } from "@/lib/api";

export const revalidate = 60;

function ymd(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}.${String(d.getMonth() + 1).padStart(2, "0")}.${String(d.getDate()).padStart(2, "0")}`;
}

export default async function Home() {
  let items: { id: number; title: string; author: string; created_at: string; excerpt: string }[];
  try {
    const rows = (await getPosts("log")).data;
    // 리스트 API엔 요약이 없어, 상세를 받아 본문 앞부분을 발췌로 쓴다(데모 규모라 N+1 허용).
    items = await Promise.all(
      rows.map(async (p) => {
        let excerpt = "";
        try {
          const d = await getPost(p.id);
          excerpt = d.data.content.replace(/\s+/g, " ").trim().slice(0, 140);
        } catch {
          /* 발췌 없으면 제목만 */
        }
        return { id: p.id, title: p.title, author: p.author, created_at: p.created_at, excerpt };
      }),
    );
  } catch (e) {
    return (
      <div className="err">
        백엔드에서 글을 불러오지 못했습니다. blog 백엔드(:3003)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section>
      <header className="masthead">
        <h1>로그</h1>
        <p>서버 렌더와 헤드리스, 러스트 CMS를 만들며 남기는 기록 · 헤드리스(Next.js) 렌더</p>
      </header>
      <div className="list">
        {items.map((p) => (
          <article className="item" key={p.id}>
            <div className="imeta">
              <span className="idate">{ymd(p.created_at)}</span>
            </div>
            <h2 className="ititle">
              <a href={`/post/${p.id}`}>{p.title}</a>
            </h2>
            {p.excerpt && <p className="iexcerpt">{p.excerpt}…</p>}
            <div className="ifoot">
              <span className="iauthor">{p.author}</span>
            </div>
          </article>
        ))}
      </div>
    </section>
  );
}
