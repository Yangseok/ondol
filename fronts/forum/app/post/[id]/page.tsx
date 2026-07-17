import { cookies } from "next/headers";
import { Badge, Card } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";
import { getPost } from "@/lib/api";

export const revalidate = 60;

export default async function PostPage({ params }: { params: { id: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let d;
  try {
    d = (await getPost(params.id)).data;
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        {tr.err_load}
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  return (
    <Card className="rounded-xl p-6">
      <div className="mb-2 flex items-center gap-2">
        <Badge>{tr.detail_board}</Badge>
      </div>
      <h1 className="text-[21px] font-extrabold leading-snug tracking-tight">{d.title}</h1>
      <div className="mt-2 flex items-center gap-2.5 border-b border-line pb-4 text-xs text-muted">
        <span className="flex h-7 w-7 items-center justify-center rounded-full bg-primary-soft text-xs font-extrabold text-primary-dark">
          {d.author.slice(0, 1)}
        </span>
        <span className="font-semibold text-ink/80">{d.author}</span>
        <span>·</span>
        <span>{new Date(d.created_at).toLocaleDateString(lang)}</span>
        <span>·</span>
        <span>{tr.hits} {d.hit.toLocaleString()}</span>
      </div>
      <div className="whitespace-pre-wrap py-5 leading-[1.75]">{d.content}</div>
      <div className="flex items-center gap-2 border-t border-line pt-4">
        <span className="rounded-xl bg-primary px-5 py-2 text-sm font-bold text-white">
          {tr.helpful}
        </span>
        <a
          href="/"
          className="rounded-xl border border-line px-5 py-2 text-sm text-muted hover:border-primary hover:text-primary"
        >
          {tr.to_list}
        </a>
      </div>
    </Card>
  );
}
