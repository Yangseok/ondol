import { assetUrl, getProduct } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

const won = (n: number) => n.toLocaleString("ko-KR");

export default async function ProductPage({ params }: { params: { id: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let p;
  try {
    p = (await getProduct(params.id)).data;
  } catch (e) {
    return (
      <div className="mt-6 rounded-card border border-line bg-paper p-6 text-muted">
        {tr.err_item}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <>
      <article className="grid items-start gap-10 py-8 md:grid-cols-2">
        <div className="flex aspect-square items-center justify-center overflow-hidden rounded-2xl bg-gradient-to-br from-stone-200 to-stone-100">
          {p.image ? (
            // eslint-disable-next-line @next/next/no-img-element
            <img src={assetUrl(p.image)} alt="" className="h-full w-full object-cover" />
          ) : (
            <span className="text-6xl opacity-30">◐</span>
          )}
        </div>
        <div>
          <h1 className="text-[26px] font-extrabold tracking-tight">{p.name}</h1>
          <div className="mt-2 text-[22px] font-extrabold [font-variant-numeric:tabular-nums]">
            {won(p.price)}{tr.won}
          </div>
          {p.summary && <p className="mt-4 text-[15px] text-ink/70">{p.summary}</p>}
          <div className="mt-3 whitespace-pre-wrap leading-7 text-ink/60">{p.content}</div>
          <div className="mt-7 flex items-center gap-3">
            <span className="rounded-xl bg-primary px-7 py-3.5 text-[15px] font-bold text-white">
              {tr.add_cart}
            </span>
            <span className="rounded-xl border border-line px-5 py-3.5 text-[15px]">♡</span>
          </div>
          <div className="mt-3 text-[13px] text-muted">
            {tr.stock(p.stock)}
          </div>
        </div>
      </article>
      <a href="/" className="text-sm text-muted hover:text-ink">
        {tr.to_list}
      </a>
    </>
  );
}
