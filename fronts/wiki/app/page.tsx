import { getWikiPages, getWikiPage } from "@/lib/api";

export const revalidate = 60;

export default async function Home() {
  // 홈 = 첫 문서(보통 "시작하기")를 본문으로 보여준다.
  try {
    const list = (await getWikiPages()).data;
    const first = list.find((p) => p.title === "시작하기") ?? list[0];
    if (!first) {
      return <div className="text-muted">문서가 없습니다.</div>;
    }
    const doc = (await getWikiPage(first.title)).data;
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
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        백엔드에서 문서를 불러오지 못했습니다. wiki 백엔드(:3005)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
}
