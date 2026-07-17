import { getProduct } from "@/lib/api";

export const revalidate = 60;

const won = (n: number) => n.toLocaleString("ko-KR");

export default async function ProductPage({ params }: { params: { id: string } }) {
  let p;
  try {
    p = (await getProduct(params.id)).data;
  } catch (e) {
    return (
      <div className="err">
        상품을 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <>
      <article className="detail">
        <div className="big" />
        <div>
          <h1>{p.name}</h1>
          <div className="price">{won(p.price)}원</div>
          {p.summary && <p className="summary">{p.summary}</p>}
          <div className="body">{p.content}</div>
          <span className="buy">장바구니에 담기</span>
          <div className="stock">재고 {p.stock}개</div>
        </div>
      </article>
      <a className="back" href="/">
        ← 목록으로
      </a>
    </>
  );
}
