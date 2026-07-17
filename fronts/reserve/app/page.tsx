import { getEvents } from "@/lib/api";

export const revalidate = 30;

function fmt(iso: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  return `${d.getMonth() + 1}.${d.getDate()} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}
const won = (n: number) => n.toLocaleString("ko-KR");

export default async function Home() {
  let events;
  try {
    events = (await getEvents()).data;
  } catch (e) {
    return (
      <div className="err">
        백엔드에서 회차를 불러오지 못했습니다. reserve 백엔드(:3009)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <section>
      <div className="head">
        <h1>공연·경기 예매</h1>
      </div>
      <div className="events">
        {events.map((ev) => {
          const soldout = ev.state === "soldout" || ev.remaining <= 0;
          return (
            <a className="event" href={`/event/${ev.id}`} key={ev.id}>
              <div className="poster">🎻</div>
              <div className="body">
                <div className="title">{ev.title}</div>
                <div className="meta">
                  {fmt(ev.starts_at)}
                  {ev.venue && ` · ${ev.venue}`}
                </div>
                <div className="row">
                  <span className={`badge${soldout ? " soldout" : ""}`}>
                    {soldout ? "매진" : "예매가능"}
                  </span>
                  <span className="remain">
                    잔여 {ev.remaining}/{ev.total} · {won(ev.price)}원~
                  </span>
                </div>
              </div>
            </a>
          );
        })}
      </div>
    </section>
  );
}
