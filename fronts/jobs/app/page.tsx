import { getPosts, getPost } from "@/lib/api";

export const revalidate = 60;

export default async function Home() {
  let items: { id: number; title: string; meta: string }[];
  try {
    const rows = (await getPosts("jobs")).data;
    // 리스트 API엔 회사·연봉(summary)이 없어 상세 본문 첫 줄(= 메타)을 쓴다(데모 규모라 N+1).
    items = await Promise.all(
      rows.map(async (p) => {
        let meta = "";
        try {
          const d = await getPost(p.id);
          meta = d.data.content.split("\n")[0] ?? "";
        } catch {
          /* 메타 없으면 제목만 */
        }
        return { id: p.id, title: p.title, meta };
      }),
    );
  } catch (e) {
    return (
      <div className="err">
        백엔드에서 공고를 불러오지 못했습니다. jobs 백엔드(:3007)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section>
      <div className="head">
        <h1>채용 공고</h1>
        <p>지금 뽑는 포지션 · 헤드리스(Next.js) 렌더</p>
      </div>
      <div className="filters">
        <span className="chip on">전체</span>
        <span className="chip">개발</span>
        <span className="chip">디자인</span>
        <span className="chip">마케팅</span>
        <span className="chip">기획</span>
      </div>
      <ul className="list">
        {items.map((p) => (
          <li className="job" key={p.id}>
            <a href={`/post/${p.id}`}>
              <span className="logo">{(p.meta || p.title).slice(0, 1)}</span>
              <span className="main">
                <span className="position">{p.title}</span>
                {p.meta && <span className="meta">{p.meta}</span>}
              </span>
              <span className="apply">지원 →</span>
            </a>
          </li>
        ))}
      </ul>
    </section>
  );
}
