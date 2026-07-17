import { getWikiPage } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

export default async function DocPage({ params }: { params: { title: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);

  const title = decodeURIComponent(params.title);
  let doc;
  try {
    doc = (await getWikiPage(title)).data;
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        {tr.err_doc} {title}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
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
}
