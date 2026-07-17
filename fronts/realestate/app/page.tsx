import { Badge, Card } from "@ondol/front-ui";
import { getPosts, getGeoPins, type GeoPin } from "@/lib/api";
import ListingsMap from "./ListingsMap";

export const revalidate = 60;

interface Listing {
  id: number;
  title: string;
  deal: string;
  price: string;
  detail: string;
}

/** 매물 사진 자리 그라디언트 — 실제 사진 업로드 전 플레이스홀더 */
const PHOTO = [
  "from-slate-300 to-slate-100",
  "from-stone-300 to-stone-100",
  "from-zinc-300 to-zinc-100",
];

const DEALS = ["전세", "월세", "매매"];

export default async function Home({ searchParams }: { searchParams: { cat?: string } }) {
  const cat = searchParams.cat ?? "";
  let items: Listing[];
  let pins: GeoPin[] = [];
  try {
    const [posts, geo] = await Promise.all([getPosts("listings", cat), getGeoPins()]);
    items = posts.data.map((p) => {
      const [price = "", ...rest] = p.summary.split(" · ");
      return { id: p.id, title: p.title, deal: p.category, price, detail: rest.join(" · ") };
    });
    // 지도 핀도 선택된 거래유형만
    pins = cat ? geo.filter((g) => g.deal === cat) : geo;
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        백엔드에서 매물을 불러오지 못했습니다. realestate 백엔드(:3008)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  return (
    <section>
      <div className="flex flex-wrap items-center gap-3">
        <div>
          <h1 className="text-[24px] font-extrabold tracking-tight">매물</h1>
          <p className="mt-0.5 text-sm text-muted">
            {cat || "전세·월세·매매"} {items.length}건 · 헤드리스(Next.js) 렌더
          </p>
        </div>
        {/* 동작하는 거래유형 필터 (D-114) */}
        <span className="ml-auto flex gap-1.5">
          <a href="/">
            <Badge variant={cat ? "outline" : "default"} className={cat ? "bg-paper" : ""}>
              전체
            </Badge>
          </a>
          {DEALS.map((d) => (
            <a key={d} href={`/?cat=${encodeURIComponent(d)}`}>
              <Badge variant={cat === d ? "default" : "outline"} className={cat === d ? "" : "bg-paper"}>
                {d}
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
              className={`relative aspect-[4/3] bg-gradient-to-br ${PHOTO[i % PHOTO.length]}`}
            >
              <Badge variant="default" className="absolute left-2.5 top-2.5 rounded-md">
                {p.deal}
              </Badge>
              <span className="absolute bottom-2.5 right-3 text-3xl opacity-25">🏠</span>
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
    </section>
  );
}
