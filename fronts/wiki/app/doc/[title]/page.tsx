import { getWikiPage } from "@/lib/api";

export const revalidate = 60;

export default async function DocPage({ params }: { params: { title: string } }) {
  const title = decodeURIComponent(params.title);
  let doc;
  try {
    doc = (await getWikiPage(title)).data;
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        문서를 불러오지 못했습니다: {title}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <article>
      <h1 className="text-[28px] font-extrabold tracking-tight">{doc.title}</h1>
      <div className="mb-6 mt-1.5 text-xs text-muted">
        최종 수정 {new Date(doc.updated_at).toLocaleDateString("ko-KR")}
      </div>
      <div className="whitespace-pre-wrap text-[15.5px] leading-[1.85] text-ink/85">
        {doc.content}
      </div>
    </article>
  );
}
