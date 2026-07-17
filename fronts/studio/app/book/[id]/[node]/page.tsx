import { getBook, getBookNode } from "@/lib/api";

export const revalidate = 60;

export default async function ReaderPage({
  params,
}: {
  params: { id: string; node: string };
}) {
  let content;
  let book;
  try {
    [content, book] = await Promise.all([getBookNode(params.id, params.node), getBook(params.id)]);
  } catch (e) {
    return (
      <div className="err">
        본문을 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  const c = content.data;

  // 읽을 수 있는 절만 추려 이전/다음 계산.
  const readable = book.nodes.filter((n) => n.kind === "section" && n.has_content);
  const idx = readable.findIndex((n) => String(n.id) === params.node);
  const prev = idx > 0 ? readable[idx - 1] : null;
  const next = idx >= 0 && idx < readable.length - 1 ? readable[idx + 1] : null;

  return (
    <article className="reader">
      <div className="crumb">
        {book.data.title}
        {idx >= 0 && ` · ${idx + 1} / ${readable.length}`}
      </div>
      <h1>{c.title}</h1>
      <div className="body">{c.content}</div>
      <div className="navrow">
        {prev ? <a href={`/book/${params.id}/${prev.id}`}>← {prev.title}</a> : <span />}
        {next ? <a href={`/book/${params.id}/${next.id}`}>{next.title} →</a> : <span />}
      </div>
      <a className="back" href={`/book/${params.id}`}>
        ← 목차
      </a>
    </article>
  );
}
