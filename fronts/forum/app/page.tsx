import { getPosts } from "@/lib/api";

export const revalidate = 60;

function ymd(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}.${String(d.getMonth() + 1).padStart(2, "0")}.${String(d.getDate()).padStart(2, "0")}`;
}

export default async function Home() {
  let rows;
  try {
    rows = (await getPosts("ask")).data;
  } catch (e) {
    return (
      <div className="err">
        백엔드에서 스레드를 불러오지 못했습니다. forum 백엔드(:3002)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section>
      <div className="banner">
        <span className="bname">질문·답변</span>
        <span className="bdesc">막히는 문제를 올리고 서로 답하는 Q&amp;A · 헤드리스(Next.js) 렌더</span>
      </div>
      <ul className="threads">
        {rows.map((p) => (
          <li className="thread" key={p.id}>
            <span className="avatar">{p.author.slice(0, 1)}</span>
            <div className="tmain">
              <a className="ttitle" href={`/post/${p.id}`}>
                {p.category === "해결됨" && <span className="solved">✓ </span>}
                {p.title}
              </a>
              <div className="tmeta">
                {p.category && p.category !== "해결됨" && <span className="cat">{p.category}</span>}
                <span className="author">{p.author}</span>
                <span className="dot">·</span>
                <span className="date">{ymd(p.created_at)}</span>
                {p.comment_count > 0 && (
                  <>
                    <span className="dot">·</span>
                    <span className="cmt">💬 {p.comment_count}</span>
                  </>
                )}
              </div>
            </div>
            <div className="tstat">
              <span className="replies">▲ {p.likes}</span>
              <span className="views">{p.hit}</span>
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}
