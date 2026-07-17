import { getProducts } from "@/lib/api";

export const revalidate = 60;

const won = (n: number) => n.toLocaleString("ko-KR");

export default async function Home() {
  let products;
  try {
    products = (await getProducts()).data;
  } catch (e) {
    return (
      <div className="err">
        백엔드에서 상품을 불러오지 못했습니다. shop 백엔드(:3006)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section>
      <div className="hero">
        <h1>여름을 담다</h1>
        <p>미니멀한 생활 도구 · 헤드리스(Next.js) 렌더</p>
      </div>
      <div className="grid">
        {products.map((p) => (
          <a className="card" href={`/product/${p.id}`} key={p.id}>
            <div className="thumb" />
            <div className="name">{p.name}</div>
            <div className="price">
              {won(p.price)}
              <span className="won"> 원</span>
            </div>
          </a>
        ))}
      </div>
    </section>
  );
}
