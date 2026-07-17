import { getPost } from "@/lib/api";

export const revalidate = 60;

export default async function ListingPage({ params }: { params: { id: string } }) {
  let d;
  try {
    d = (await getPost(params.id)).data;
  } catch (e) {
    return (
      <div className="err">
        매물을 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  const lines = d.content.split("\n");
  const dealPrice = lines[0] ?? "";
  const detail = lines[1] ?? "";
  const body = lines.slice(2).join("\n").trim();
  const sp = dealPrice.indexOf(" ");
  const deal = sp > 0 ? dealPrice.slice(0, sp) : dealPrice;
  const price = sp > 0 ? dealPrice.slice(sp + 1) : "";
  return (
    <article className="post">
      <div className="top">{deal && <span className="deal">{deal}</span>}</div>
      <h1>{d.title}</h1>
      <div className="price2">{price}</div>
      <div className="detail2">{detail}</div>
      <div className="body2">{body}</div>
      <span className="cta">방문 예약</span>
      <br />
      <a className="back" href="/">
        ← 목록으로
      </a>
    </article>
  );
}
