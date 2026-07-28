import { assetUrl, getProduct, siteUrl } from "@/lib/api";
import { cookies } from "next/headers";
import type { Metadata } from "next";
import { jsonLd, productJsonLd } from "@ondol/front-lib";
import { excerpt, pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

// 동적 SEO 메타 (D-125) — 상품명 + 요약(없으면 본문 발췌)
export async function generateMetadata({ params }: { params: { id: string } }): Promise<Metadata> {
  try {
    const { data } = await getProduct(params.id);
    const description = data.summary || excerpt(data.content);
    return {
      title: data.name,
      description,
      openGraph: { title: data.name, description, type: "website" },
    };
  } catch {
    return {};
  }
}

const won = (n: number) => n.toLocaleString("ko-KR");

export default async function ProductPage({ params }: { params: { id: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let p;
  let rating: number | null = null;
  let reviews: { id: number; author: string; rating: number; content: string; created_at: string }[] = [];
  try {
    const res = await getProduct(params.id);
    p = res.data;
    rating = res.rating;
    reviews = res.reviews ?? [];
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
      {/* 구조화 데이터 (D-166) — 검색엔진이 이 페이지를 "상품"으로 이해하게 한다.
          서버 렌더(트랙 A)는 D-041 에서 이미 넣었는데 헤드리스만 비어 있었다. */}
      <script
        type="application/ld+json"
        dangerouslySetInnerHTML={{
          __html: jsonLd(
            productJsonLd({
              name: p.name,
              description: p.summary || undefined,
              image: p.image ? assetUrl(p.image) : undefined,
              price: p.price,
              inStock: (p.stock ?? 1) > 0,
              rating,
              reviewCount: reviews.length,
            }),
          ),
        }}
      />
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
            {/* 장바구니(쓰기)는 서버 flow(/shop/item/{id})로 핸드오프 — D-121 */}
            <a
              href={`${siteUrl()}/shop/item/${p.id}`}
              className="rounded-xl bg-primary px-7 py-3.5 text-[15px] font-bold text-white hover:bg-primary-dark"
            >
              {tr.add_cart}
            </a>
            <span className="rounded-xl border border-line px-5 py-3.5 text-[15px]">♡</span>
          </div>
          <div className="mt-3 text-[13px] text-muted">
            {tr.stock(p.stock)}
          </div>
        </div>
      </article>

      {/* 구매 후기 (D-121) — 별점 요약 + 목록 */}
      <section className="border-t border-line py-8">
        <div className="flex items-baseline gap-2.5">
          <h2 className="text-lg font-extrabold tracking-tight">{tr.reviews}</h2>
          {rating != null ? (
            <span className="text-[15px] font-bold text-amber-500">
              ★ {rating.toFixed(1)}
              <span className="ml-1 text-[13px] font-medium text-muted">
                {tr.review_count(reviews.length)}
              </span>
            </span>
          ) : (
            <span className="text-[13px] text-muted">{tr.no_reviews}</span>
          )}
        </div>
        {reviews.length > 0 && (
          <ul className="mt-4 flex flex-col gap-4">
            {reviews.map((r) => (
              <li key={r.id} className="border-b border-line/60 pb-4 last:border-0">
                <div className="mb-1 flex items-center gap-2 text-xs text-muted">
                  <span className="text-amber-500">{"★".repeat(r.rating)}{"☆".repeat(Math.max(0, 5 - r.rating))}</span>
                  <span className="font-semibold text-ink/70">{r.author}</span>
                  <span>·</span>
                  <span>{new Date(r.created_at).toLocaleDateString(lang)}</span>
                </div>
                <p className="whitespace-pre-wrap text-[14px] leading-6 text-ink/85">{r.content}</p>
              </li>
            ))}
          </ul>
        )}
      </section>

      <a href="/" className="text-sm text-muted hover:text-ink">
        {tr.to_list}
      </a>
    </>
  );
}
