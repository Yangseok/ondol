import { getWikiPages, getWikiPage } from "@/lib/api";

export const revalidate = 60;

export default async function Home() {
  // 홈 = 첫 문서(보통 "시작하기")를 본문으로 보여준다.
  try {
    const list = (await getWikiPages()).data;
    const first = list.find((p) => p.title === "시작하기") ?? list[0];
    if (!first) {
      return <div className="err">문서가 없습니다.</div>;
    }
    const doc = (await getWikiPage(first.title)).data;
    return (
      <article>
        <h1>{doc.title}</h1>
        <div className="updated">최종 수정 {new Date(doc.updated_at).toLocaleDateString("ko-KR")}</div>
        <div className="body">{doc.content}</div>
      </article>
    );
  } catch (e) {
    return (
      <div className="err">
        백엔드에서 문서를 불러오지 못했습니다. wiki 백엔드(:3005)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
}
