import { getProduct } from "@/lib/api";

export const revalidate = 60;

const won = (n: number) => n.toLocaleString("ko-KR");

export default async function ProductPage({ params }: { params: { id: string } }) {
  let p;
  try {
    p = (await getProduct(params.id)).data;
  } catch (e) {
    return (
      <div className="mt-6 rounded-card border border-line bg-paper p-6 text-muted">
        상품을 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <>
      <article className="grid items-start gap-10 py-8 md:grid-cols-2">
        <div className="flex aspect-square items-center justify-center rounded-2xl bg-gradient-to-br from-stone-200 to-stone-100">
          <span className="text-6xl opacity-30">◐</span>
        </div>
        <div>
          <h1 className="text-[26px] font-extrabold tracking-tight">{p.name}</h1>
          <div className="mt-2 text-[22px] font-extrabold [font-variant-numeric:tabular-nums]">
            {won(p.price)}원
          </div>
          {p.summary && <p className="mt-4 text-[15px] text-ink/70">{p.summary}</p>}
          <div className="mt-3 whitespace-pre-wrap leading-7 text-ink/60">{p.content}</div>
          <div className="mt-7 flex items-center gap-3">
            <span className="rounded-xl bg-primary px-7 py-3.5 text-[15px] font-bold text-white">
              장바구니에 담기
            </span>
            <span className="rounded-xl border border-line px-5 py-3.5 text-[15px]">♡</span>
          </div>
          <div className="mt-3 text-[13px] text-muted">
            재고 {p.stock}개 · 오늘 주문 시 내일 출발
          </div>
        </div>
      </article>
      <a href="/" className="text-sm text-muted hover:text-ink">
        ← 목록으로
      </a>
    </>
  );
}
