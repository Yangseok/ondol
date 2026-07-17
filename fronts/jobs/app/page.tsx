import { getPosts } from "@/lib/api";

export const revalidate = 60;

export default async function Home() {
  let items: { id: number; title: string; meta: string; category: string }[];
  try {
    // 목록 API가 summary(회사·지역·경력·연봉)와 category(직무)를 제공(D-112 후속) — N+1 제거
    items = (await getPosts("jobs")).data.map((p) => ({
      id: p.id,
      title: p.title,
      meta: p.summary,
      category: p.category,
    }));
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
              {p.category && <span className="chip on">{p.category}</span>}
              <span className="apply">지원 →</span>
            </a>
          </li>
        ))}
      </ul>
    </section>
  );
}
