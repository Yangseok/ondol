import { Badge, Card } from "@ondol/front-ui";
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
      <Card className="p-6 text-muted">
        백엔드에서 회차를 불러오지 못했습니다. reserve 백엔드(:3009)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  return (
    <section>
      <h1 className="text-[24px] font-extrabold tracking-tight">공연·경기 예매</h1>
      <p className="mt-0.5 text-sm text-muted">좌석 선점·대기열은 서버 예매 flow(D-104)로 진행</p>

      <div className="mt-5 grid gap-5 sm:grid-cols-2">
        {events.map((ev) => {
          const stay = ev.kind === "stay";
          const soldout = ev.state === "soldout" || ev.remaining <= 0;
          const ratio = ev.total > 0 ? ev.remaining / ev.total : 0;
          const icon = stay ? "🏨" : ev.capacity != null ? "🚌" : "🎻";
          return (
            <a
              key={ev.id}
              href={`/event/${ev.id}`}
              className="group overflow-hidden rounded-card border border-line bg-paper shadow-card transition-all hover:-translate-y-1 hover:shadow-lift"
            >
              <div className="flex aspect-video items-center justify-center bg-gradient-to-br from-[#0a2a6b] to-primary text-5xl">
                {icon}
              </div>
              <div className="p-4">
                <div className="text-[17px] font-extrabold tracking-tight">{ev.title}</div>
                <div className="mt-0.5 text-[13px] text-muted">
                  {fmt(ev.starts_at)}
                  {ev.venue && `${ev.starts_at ? " · " : ""}${ev.venue}`}
                </div>
                <div className="mt-3 flex items-center gap-2">
                  <Badge variant={soldout ? "muted" : "soft"}>
                    {stay ? "숙박" : soldout ? "매진" : "예매가능"}
                  </Badge>
                  <span className="text-xs text-muted [font-variant-numeric:tabular-nums]">
                    {stay
                      ? `빈 객실 ${ev.remaining}/${ev.total} · ${won(ev.price)}원/박`
                      : `잔여 ${ev.remaining}/${ev.total} · ${won(ev.price)}원~`}
                  </span>
                </div>
                {/* 잔여율 바 */}
                <div className="mt-2.5 h-1.5 overflow-hidden rounded-full bg-line">
                  <div
                    className="h-full rounded-full bg-primary transition-all"
                    style={{ width: `${Math.round(ratio * 100)}%` }}
                  />
                </div>
              </div>
            </a>
          );
        })}
      </div>
    </section>
  );
}
