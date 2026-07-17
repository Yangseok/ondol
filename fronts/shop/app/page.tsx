import { getProducts } from "@/lib/api";

export const revalidate = 60;

const won = (n: number) => n.toLocaleString("ko-KR");

/** 상품 자리 그라디언트 — 실제 이미지 업로드 전의 미니멀 플레이스홀더 */
const TONES = [
  "from-stone-200 to-stone-100",
  "from-zinc-200 to-neutral-100",
  "from-amber-100 to-orange-50",
  "from-slate-200 to-gray-100",
];

export default async function Home() {
  let products;
  try {
    products = (await getProducts()).data;
  } catch (e) {
    return (
      <div className="mt-6 rounded-card border border-line bg-paper p-6 text-muted">
        백엔드에서 상품을 불러오지 못했습니다. shop 백엔드(:3006)가 기동 중인지 확인하세요.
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
          Summer Collection
        </div>
        <h1 className="mt-2 text-[32px] font-extrabold tracking-tight">여름을 담다</h1>
        <p className="mt-1.5 text-sm opacity-75">미니멀한 생활 도구 · 헤드리스(Next.js) 렌더</p>
        <a
          href="#grid"
          className="mt-6 inline-block rounded-full bg-white px-6 py-2.5 text-sm font-bold text-ink"
        >
          지금 쇼핑 →
        </a>
      </div>

      {/* 상품 그리드 */}
      <div id="grid" className="grid grid-cols-2 gap-x-5 gap-y-9 md:grid-cols-3 lg:grid-cols-4">
        {products.map((p, i) => (
          <a key={p.id} href={`/product/${p.id}`} className="group">
            <div
              className={`flex aspect-square items-center justify-center rounded-xl bg-gradient-to-br ${TONES[i % TONES.length]} transition-shadow group-hover:shadow-lift`}
            >
              <span className="text-4xl opacity-30">◐</span>
            </div>
            <div className="mt-3 text-[15px] font-semibold tracking-tight">{p.name}</div>
            <div className="mt-0.5 text-[15px] font-extrabold [font-variant-numeric:tabular-nums]">
              {won(p.price)}
              <span className="ml-0.5 text-xs font-medium text-muted">원</span>
            </div>
            {p.stock <= 15 && (
              <div className="mt-0.5 text-[11px] font-semibold text-hot">품절 임박 · {p.stock}개</div>
            )}
          </a>
        ))}
      </div>
    </section>
  );
}
