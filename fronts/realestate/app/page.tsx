import { getPosts } from "@/lib/api";

export const revalidate = 60;

interface Listing {
  id: number;
  title: string;
  deal: string;
  price: string;
  detail: string;
}

export default async function Home() {
  let items: Listing[];
  try {
    // 목록 API가 category(거래유형)·summary("가격 · 면적 · 층 · 지역")를 제공(D-112 후속) — N+1 제거
    items = (await getPosts("listings")).data.map((p) => {
      const [price = "", ...rest] = p.summary.split(" · ");
      return { id: p.id, title: p.title, deal: p.category, price, detail: rest.join(" · ") };
    });
  } catch (e) {
    return (
      <div className="err">
        백엔드에서 매물을 불러오지 못했습니다. realestate 백엔드(:3008)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section>
      <div className="head">
        <h1>매물</h1>
        <span className="mapnote">🗺 지도 보기 (연동 예정)</span>
      </div>
      <div className="grid">
        {items.map((p) => (
          <a className="card" href={`/listing/${p.id}`} key={p.id}>
            <div className="photo">{p.deal && <span className="deal">{p.deal}</span>}</div>
            <div className="body">
              <div className="price">{p.price}</div>
              <div className="name">{p.title}</div>
              <div className="detail">{p.detail}</div>
            </div>
          </a>
        ))}
      </div>
    </section>
  );
}
