import { Badge, Card, Pager } from "@ondol/front-ui";
import { assetUrl, getPosts, getGeoPins, type GeoPin } from "@/lib/api";
import ListingsMap from "./ListingsMap";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

interface Listing {
  id: number;
  title: string;
  deal: string;
  price: string;
  detail: string;
  cover: string;
}

/** 매물 사진 자리 그라디언트 — 실제 사진 업로드 전 플레이스홀더 */
const PHOTO = [
  "from-slate-300 to-slate-100",
  "from-stone-300 to-stone-100",
  "from-zinc-300 to-zinc-100",
];

const DEALS = ["전세", "월세", "매매"];

export default async function Home({
  searchParams,
}: {
  searchParams: { cat?: string; page?: string };
}) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  const cat = searchParams.cat ?? "";
  const pg = Math.max(1, parseInt(searchParams.page ?? "1", 10) || 1);
  let items: Listing[];
  let paging;
  let pins: GeoPin[] = [];
  try {
    const [posts, geo] = await Promise.all([getPosts("listings", cat, pg), getGeoPins()]);
    paging = posts.page;
    items = posts.data.map((p) => {
      const [price = "", ...rest] = p.summary.split(" · ");
      return { id: p.id, title: p.title, deal: p.category, price, detail: rest.join(" · "), cover: p.cover_image };
    });
    // 지도 핀도 선택된 거래유형만
    pins = cat ? geo.filter((g) => g.deal === cat) : geo;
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
    <section>
      <div className="flex flex-wrap items-center gap-3">
        <div>
          <h1 className="text-[24px] font-extrabold tracking-tight">{tr.title}</h1>
          <p className="mt-0.5 text-sm text-muted">
            {tr.sub(items.length, cat)}
          </p>
        </div>
        {/* 동작하는 거래유형 필터 (D-114) */}
        <span className="ml-auto flex gap-1.5">
          <a href="/">
            <Badge variant={cat ? "outline" : "default"} className={cat ? "bg-paper" : ""}>
              {tr.chip_all}
            </Badge>
          </a>
          {DEALS.map((d) => (
            <a key={d} href={`/?cat=${encodeURIComponent(d)}`}>
              <Badge variant={cat === d ? "default" : "outline"} className={cat === d ? "" : "bg-paper"}>
                {tr.deals[d] ?? d}
              </Badge>
            </a>
          ))}
        </span>
      </div>

      {/* 지도 (D-114, Leaflet+OSM) — 가격 핀 클릭 시 상세로 */}
      <div className="mt-4">
        <ListingsMap pins={pins} />
      </div>

      <div className="mt-5 grid grid-cols-1 gap-5 sm:grid-cols-2 lg:grid-cols-3">
        {items.map((p, i) => (
          <a
            key={p.id}
            href={`/listing/${p.id}`}
            className="group overflow-hidden rounded-card border border-line bg-paper shadow-card transition-all hover:-translate-y-1 hover:shadow-lift"
          >
            <div
              className={`relative aspect-[4/3] overflow-hidden bg-gradient-to-br ${PHOTO[i % PHOTO.length]}`}
            >
              {p.cover && (
                // eslint-disable-next-line @next/next/no-img-element
                <img
                  src={assetUrl(p.cover)}
                  alt=""
                  className="h-full w-full object-cover transition-transform duration-300 group-hover:scale-[1.04]"
                  loading="lazy"
                />
              )}
              <Badge variant="default" className="absolute left-2.5 top-2.5 rounded-md">
                {p.deal}
              </Badge>
              {!p.cover && <span className="absolute bottom-2.5 right-3 text-3xl opacity-25">🏠</span>}
            </div>
            <div className="p-4">
              <div className="text-[18px] font-extrabold tracking-tight [font-variant-numeric:tabular-nums]">
                {p.price}
              </div>
              <div className="mt-0.5 text-[14px] text-ink/75">{p.title}</div>
              <div className="mt-1 text-[12.5px] text-muted">{p.detail}</div>
            </div>
          </a>
        ))}
      </div>
      {/* 페이지네이션 (D-125) — 거래유형 필터(cat) 보존. 지도 핀은 전체 유지 */}
      <Pager
        page={paging.page}
        perPage={paging.per_page}
        total={paging.total}
        href={(n) => {
          const qs = new URLSearchParams();
          if (cat) qs.set("cat", cat);
          if (n > 1) qs.set("page", String(n));
          const s = qs.toString();
          return s ? `/?${s}` : "/";
        }}
      />
    </section>
  );
}
