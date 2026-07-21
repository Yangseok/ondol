import { Pager } from "@ondol/front-ui";
import { assetUrl, getProducts } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

const won = (n: number) => n.toLocaleString("ko-KR");

/** 상품 자리 그라디언트 — 실제 이미지 업로드 전의 미니멀 플레이스홀더 */
const TONES = [
  "from-stone-200 to-stone-100",
  "from-zinc-200 to-neutral-100",
  "from-amber-100 to-orange-50",
  "from-slate-200 to-gray-100",
];

export default async function Home({ searchParams }: { searchParams: { page?: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  const pg = Math.max(1, parseInt(searchParams.page ?? "1", 10) || 1);
  let products;
  let paging;
  try {
    const list = await getProducts("", pg);
    products = list.data;
    paging = list.page;
  } catch (e) {
    return (
      <div className="mt-6 rounded-card border border-line bg-paper p-6 text-muted">
        {tr.err_load}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section>
      {/* 히어로 */}
      <div className="my-6 rounded-2xl bg-gradient-to-br from-[#15181c] to-[#33383f] px-8 py-14 text-center text-white">
        <div className="font-mono text-[11px] uppercase tracking-[.2em] opacity-70">
          {tr.hero_kicker}
        </div>
        <h1 className="mt-2 text-[32px] font-extrabold tracking-tight">{tr.hero_title}</h1>
        <p className="mt-1.5 text-sm opacity-75">{tr.hero_desc}</p>
        <a
          href="#grid"
          className="mt-6 inline-block rounded-full bg-white px-6 py-2.5 text-sm font-bold text-ink"
        >
          {tr.hero_cta}
        </a>
      </div>

      {/* 상품 그리드 */}
      <div id="grid" className="grid grid-cols-2 gap-x-5 gap-y-9 md:grid-cols-3 lg:grid-cols-4">
        {products.map((p, i) => (
          <a key={p.id} href={`/product/${p.id}`} className="group">
            <div
              className={`overflow-hidden flex aspect-square items-center justify-center rounded-xl bg-gradient-to-br ${TONES[i % TONES.length]} transition-shadow group-hover:shadow-lift`}
            >
              {p.image ? (
                // eslint-disable-next-line @next/next/no-img-element
                <img
                  src={assetUrl(p.image)}
                  alt=""
                  className="h-full w-full object-cover transition-transform duration-300 group-hover:scale-[1.04]"
                  loading="lazy"
                />
              ) : (
                <span className="text-4xl opacity-30">◐</span>
              )}
            </div>
            <div className="mt-3 text-[15px] font-semibold tracking-tight">{p.name}</div>
            <div className="mt-0.5 text-[15px] font-extrabold [font-variant-numeric:tabular-nums]">
              {won(p.price)}
              <span className="ml-0.5 text-xs font-medium text-muted">{tr.won}</span>
            </div>
            {p.stock <= 15 && (
              <div className="mt-0.5 text-[11px] font-semibold text-hot">{tr.low_stock(p.stock)}</div>
            )}
          </a>
        ))}
      </div>
      {/* 페이지네이션 (D-125) */}
      <Pager
        page={paging.page}
        perPage={paging.per_page}
        total={paging.total}
        href={(n) => (n > 1 ? `/?page=${n}` : "/")}
      />
    </section>
  );
}
