import { getPosts, getPost } from "@/lib/api";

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
    const rows = (await getPosts("listings")).data;
    // 리스트 API엔 거래유형·가격이 없어 상세 본문(1줄=거래유형+가격, 2줄=면적/층/지역)을 쓴다(N+1).
    items = await Promise.all(
      rows.map(async (p) => {
        let deal = "";
        let price = "";
        let detail = "";
        try {
          const d = await getPost(p.id);
          const lines = d.data.content.split("\n");
          const [dealPrice = "", det = ""] = lines;
          const sp = dealPrice.indexOf(" ");
          deal = sp > 0 ? dealPrice.slice(0, sp) : dealPrice;
          price = sp > 0 ? dealPrice.slice(sp + 1) : "";
          detail = det;
        } catch {
          /* 없으면 제목만 */
        }
        return { id: p.id, title: p.title, deal, price, detail };
      }),
    );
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
