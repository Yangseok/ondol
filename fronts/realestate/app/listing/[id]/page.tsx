import { Badge } from "@ondol/front-ui";
import { getPost } from "@/lib/api";

export const revalidate = 60;

export default async function ListingPage({ params }: { params: { id: string } }) {
  let d;
  try {
    d = (await getPost(params.id)).data;
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        매물을 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  const lines = d.content.split("\n");
  const dealPrice = lines[0] ?? "";
  const detail = lines[1] ?? "";
  const body = lines.slice(2).join("\n").trim();
  const sp = dealPrice.indexOf(" ");
  const deal = sp > 0 ? dealPrice.slice(0, sp) : dealPrice;
  const price = sp > 0 ? dealPrice.slice(sp + 1) : "";
  return (
    <article className="mx-auto max-w-2xl">
      <div className="relative aspect-video overflow-hidden rounded-2xl bg-gradient-to-br from-slate-300 to-slate-100">
        {deal && (
          <Badge variant="default" className="absolute left-3 top-3 rounded-md">
            {deal}
          </Badge>
        )}
        <span className="absolute bottom-4 right-5 text-5xl opacity-25">🏠</span>
      </div>
      <h1 className="mt-5 text-[24px] font-extrabold tracking-tight">{d.title}</h1>
      <div className="mt-1 text-[22px] font-extrabold text-primary-dark [font-variant-numeric:tabular-nums]">
        {price}
      </div>
      <div className="mt-1 text-sm text-muted">{detail}</div>
      <div className="mt-5 whitespace-pre-wrap border-t border-line pt-5 leading-7 text-ink/70">
        {body}
      </div>
      <div className="mt-7 flex items-center gap-2.5">
        <span className="rounded-xl bg-primary px-7 py-3 text-[15px] font-bold text-white">
          방문 예약
        </span>
        <span className="rounded-xl border border-line px-5 py-3 text-[15px] text-muted">
          ☎ 문의
        </span>
      </div>
      <a href="/" className="mt-6 inline-block text-sm text-muted hover:text-primary">
        ← 목록으로
      </a>
    </article>
  );
}
