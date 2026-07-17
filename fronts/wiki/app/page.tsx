import { getWikiPages, getWikiPage } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

export default async function Home() {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);

  // 홈 = 첫 문서(보통 "시작하기")를 본문으로 보여준다.
  try {
    const list = (await getWikiPages()).data;
    const first = list.find((p) => p.title === "시작하기") ?? list[0];
    if (!first) {
      return <div className="text-muted">{tr.no_docs}</div>;
    }
    const doc = (await getWikiPage(first.title)).data;
    return (
      <article>
        <h1 className="text-[28px] font-extrabold tracking-tight">{doc.title}</h1>
        <div className="mb-6 mt-1.5 text-xs text-muted">
          {tr.updated} {new Date(doc.updated_at).toLocaleDateString(lang)}
        </div>
        <div className="whitespace-pre-wrap text-[15.5px] leading-[1.85] text-ink/85">
          {doc.content}
        </div>
      </article>
    );
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        {tr.err_load}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
}
