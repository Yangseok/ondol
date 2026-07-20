import { Badge, Card } from "@ondol/front-ui";
import { getPost, siteUrl } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

export default async function JobPage({ params }: { params: { id: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let d;
  try {
    d = (await getPost(params.id)).data;
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        {tr.err_item}
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  const [meta, ...rest] = d.content.split("\n");
  const company = meta?.split(" · ")[0] ?? "";
  return (
    <>
      <Card className="rounded-xl p-6">
        <div className="flex items-start gap-4">
          <span className="flex h-14 w-14 flex-none items-center justify-center rounded-2xl bg-primary-soft text-2xl font-extrabold text-primary-dark">
            {company.slice(0, 1)}
          </span>
          <div className="min-w-0">
            <h1 className="text-[22px] font-extrabold leading-snug tracking-tight">{d.title}</h1>
            <div className="mt-1 text-sm font-semibold text-primary-dark">{meta}</div>
          </div>
        </div>
        <div className="mt-5 flex flex-wrap gap-1.5 border-b border-line pb-5">
          <Badge>{company}</Badge>
          <Badge variant="outline">{tr.exp}</Badge>
          <Badge variant="outline">{tr.full_time}</Badge>
        </div>
        <div className="whitespace-pre-wrap py-5 leading-7 text-ink/80">
          {rest.join("\n").trim()}
        </div>
        <div className="flex items-center gap-2 border-t border-line pt-5">
          {/* 지원(쓰기)은 서버 flow(/jobs/{id})로 핸드오프 — D-121 */}
          <a
            href={`${siteUrl()}/jobs/${params.id}`}
            className="rounded-xl bg-primary px-7 py-3 text-[15px] font-bold text-white hover:bg-primary-dark"
          >
            {tr.apply}
          </a>
          <span className="rounded-xl border border-line px-5 py-3 text-[15px] text-muted">
            {tr.scrap}
          </span>
        </div>
      </Card>
      <a href="/" className="mt-4 inline-block text-sm text-muted hover:text-primary">
        {tr.to_list}
      </a>
    </>
  );
}
