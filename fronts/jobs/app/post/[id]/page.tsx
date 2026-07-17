import { getPost } from "@/lib/api";

export const revalidate = 60;

export default async function JobPage({ params }: { params: { id: string } }) {
  let d;
  try {
    d = (await getPost(params.id)).data;
  } catch (e) {
    return (
      <div className="err">
        공고를 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  const [meta, ...rest] = d.content.split("\n");
  return (
    <>
      <article className="post">
        <h1>{d.title}</h1>
        <div className="meta2">{meta}</div>
        <div className="body">{rest.join("\n").trim()}</div>
        <span className="cta">지원하기</span>
      </article>
      <a className="back" href="/">
        ← 목록으로
      </a>
    </>
  );
}
