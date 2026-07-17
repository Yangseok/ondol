import { getPost } from "@/lib/api";

export const revalidate = 60;

export default async function PostPage({ params }: { params: { id: string } }) {
  let d;
  try {
    d = (await getPost(params.id)).data;
  } catch (e) {
    return (
      <div className="err">
        스레드를 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <article className="post">
      <h1>{d.title}</h1>
      <div className="meta">
        {d.author} · {new Date(d.created_at).toLocaleDateString("ko-KR")} · 조회 {d.hit}
      </div>
      <div className="body">{d.content}</div>
      <a className="back" href="/">
        ← 목록으로
      </a>
    </article>
  );
}
