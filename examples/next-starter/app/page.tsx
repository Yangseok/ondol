// 홈 — 헤드리스로 rBoard 콘텐츠를 렌더하는 예시 (D-066 P3)
import { getSite } from "../lib/rboard";

export default async function Home() {
  const data = await getSite();
  return (
    <section>
      <h1>{data.site.name}</h1>
      <p>{data.site.description}</p>
      <p style={{ opacity: 0.6 }}>
        render mode: <code>{data.render_mode}</code> · theme: <code>{data.theme}</code>
      </p>
      <p>
        이 페이지는 rBoard의 <code>/api/site</code>(공개·CORS)에서 받은 데이터로 렌더됩니다.
        게시판/글 목록은 <code>lib/rboard.ts</code>의 <code>getBoards/getPosts</code>로 확장하세요.
      </p>
    </section>
  );
}
