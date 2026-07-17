import { getPosts } from "@/lib/api";

// ISR: 백엔드 콘텐츠를 60초 주기로 정적 재생성
export const revalidate = 60;

function ymd(iso: string): string {
  const d = new Date(iso);
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  return `${mm}-${dd}`;
}

export default async function Home() {
  let rows;
  try {
    rows = (await getPosts("gd")).data;
  } catch (e) {
    return (
      <div className="err">
        백엔드에서 갤러리 글을 불러오지 못했습니다. community 백엔드(:3001)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section className="gall">
      <div className="banner">
        <span className="bname">디자인 갤러리</span>
        <span className="bdesc">작업물·레퍼런스·질문 · 헤드리스(Next.js) 렌더</span>
      </div>
      <table className="gtable">
        <thead>
          <tr>
            <th className="num">번호</th>
            <th>제목</th>
            <th className="who">작성자</th>
            <th className="date">날짜</th>
            <th className="num">조회</th>
            <th className="num">추천</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((p) => (
            <tr key={p.id}>
              <td className="num">{p.likes >= 10 ? "🔥" : p.id}</td>
              <td className="ti">
                {p.category && <span className="cat">{p.category}</span>}
                <a href={`/post/${p.id}`}>{p.title}</a>
                {p.comment_count > 0 && <span className="cc">[{p.comment_count}]</span>}
              </td>
              <td className="who">{p.author}</td>
              <td className="date">{ymd(p.created_at)}</td>
              <td className="num">{p.hit}</td>
              <td className="num rec">{p.likes}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
