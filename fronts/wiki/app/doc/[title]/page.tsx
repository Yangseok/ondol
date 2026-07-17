import { getWikiPage } from "@/lib/api";

export const revalidate = 60;

export default async function DocPage({ params }: { params: { title: string } }) {
  const title = decodeURIComponent(params.title);
  let doc;
  try {
    doc = (await getWikiPage(title)).data;
  } catch (e) {
    return (
      <div className="err">
        문서를 불러오지 못했습니다: {title}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <article>
      <h1>{doc.title}</h1>
      <div className="updated">최종 수정 {new Date(doc.updated_at).toLocaleDateString("ko-KR")}</div>
      <div className="body">{doc.content}</div>
    </article>
  );
}
