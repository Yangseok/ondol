import { Badge, Card } from "@ondol/front-ui";
import { assetUrl, getListings, getGeoPins, type GeoPin, type ListingRow } from "@/lib/api";
import ListingsMap from "./ListingsMap";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

/** 매물 사진 자리 그라디언트 — 실제 사진 업로드 전 플레이스홀더 */
const PHOTO = [
  "from-slate-300 to-slate-100",
  "from-stone-300 to-stone-100",
  "from-zinc-300 to-zinc-100",
];

const DEALS = ["전세", "월세", "매매"];
const AREAS = ["small", "medium", "large"];

/** 현재 필터를 보존하며 한 축만 바꾸는 링크 (D-128) */
function filterHref(base: { cat: string; area: string }, patch: Partial<typeof base>): string {
  const merged = { ...base, ...patch };
  const qs = new URLSearchParams();
  if (merged.cat) qs.set("cat", merged.cat);
  if (merged.area) qs.set("area", merged.area);
  const s = qs.toString();
  return s ? `/?${s}` : "/";
}

export default async function Home({
  searchParams,
}: {
  searchParams: { cat?: string; area?: string };
}) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  const cat = searchParams.cat ?? "";
  const area = searchParams.area ?? "";
  const cur = { cat, area };
  let items: ListingRow[];
  let pins: GeoPin[] = [];
  try {
    // 구조화 검색(D-128) — 거래유형·면적 밴드 고급 필터를 사이트 도메인 테이블에서.
    const [listings, geo] = await Promise.all([getListings(cat, area), getGeoPins()]);
    items = listings;
    // 지도 핀도 선택된 거래유형만(면적은 목록에만 적용 — 핀엔 면적 데이터 없음)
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
        {/* 동작하는 거래유형 필터 (D-114) — 면적 필터 보존 */}
        <span className="ml-auto flex gap-1.5">
          <a href={filterHref(cur, { cat: "" })}>
            <Badge variant={cat ? "outline" : "default"} className={cat ? "bg-paper" : ""}>
              {tr.chip_all}
            </Badge>
          </a>
          {DEALS.map((d) => (
            <a key={d} href={filterHref(cur, { cat: d })}>
              <Badge variant={cat === d ? "default" : "outline"} className={cat === d ? "" : "bg-paper"}>
                {tr.deals[d] ?? d}
              </Badge>
            </a>
          ))}
        </span>
      </div>

      {/* 고급 필터: 면적 밴드 (D-128) — 구조화 도메인 테이블(re_details) 기반 */}
      <div className="mt-2 flex flex-wrap items-center gap-1.5">
        <span className="mr-1 text-[11px] font-bold uppercase tracking-wider text-muted">
          {tr.area_label}
        </span>
        <a href={filterHref(cur, { area: "" })}>
          <Badge variant={area ? "outline" : "soft"} className={area ? "bg-paper" : ""}>
            {tr.chip_all}
          </Badge>
        </a>
        {AREAS.map((a) => (
          <a key={a} href={filterHref(cur, { area: a })}>
            <Badge variant={area === a ? "default" : "outline"} className={area === a ? "" : "bg-paper"}>
              {tr.areas[a] ?? a}
            </Badge>
          </a>
        ))}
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
              <div className="mt-1 text-[12.5px] text-muted">
                {[p.area_m2 ? `${p.area_m2}㎡` : "", p.floor ? `${p.floor}층` : "", p.district]
                  .filter(Boolean)
                  .join(" · ")}
              </div>
            </div>
          </a>
        ))}
      </div>
      {items.length === 0 && (
        <p className="mt-8 text-center text-sm text-muted">{tr.chip_all} · 0</p>
      )}
    </section>
  );
}
