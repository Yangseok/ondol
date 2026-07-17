import { getEvents, getSeats, bookingUrl } from "@/lib/api";

export const revalidate = 30;

const won = (n: number) => n.toLocaleString("ko-KR");

// seat_no 접두(VIP-/R-/S-)로 등급을 도출한다.
function grade(seatNo: string): "vip" | "r" | "s" | "" {
  const g = seatNo.split("-")[0]?.toUpperCase();
  if (g === "VIP") return "vip";
  if (g === "R") return "r";
  if (g === "S") return "s";
  return "";
}
const GRADE_ORDER: Array<"vip" | "r" | "s"> = ["vip", "r", "s"];
const GRADE_LABEL: Record<string, string> = { vip: "VIP", r: "R", s: "S" };
const GRADE_BG: Record<string, string> = {
  vip: "bg-[var(--g-vip)]",
  r: "bg-[var(--g-r)]",
  s: "bg-[var(--g-s)]",
};

export default async function EventPage({ params }: { params: { id: string } }) {
  let seats;
  let ev;
  try {
    const [seatList, events] = await Promise.all([getSeats(params.id), getEvents()]);
    seats = seatList.data;
    ev = events.data.find((e) => String(e.id) === params.id);
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        좌석 정보를 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }

  const bands = GRADE_ORDER.map((g) => ({
    g,
    seats: seats.filter((s) => grade(s.seat_no) === g),
  })).filter((b) => b.seats.length > 0);

  return (
    <section className="mx-auto max-w-xl">
      <div className="text-center">
        <h1 className="text-[22px] font-extrabold tracking-tight">{ev?.title ?? "좌석 선택"}</h1>
        {ev && (
          <p className="mt-1 text-[13px] text-muted">
            {ev.venue} · {won(ev.price)}원
          </p>
        )}
      </div>

      <div className="mt-5 rounded-t-3xl rounded-b-md bg-gradient-to-b from-[#20242c] to-[#2f343d] py-2.5 text-center font-mono text-xs tracking-[.4em] text-white/80">
        STAGE
      </div>

      <div className="mt-4 flex flex-col gap-2">
        {bands.map((b) => (
          <div key={b.g} className="flex items-center gap-2.5">
            <span className="w-8 flex-none font-mono text-xs font-extrabold text-muted">
              {GRADE_LABEL[b.g]}
            </span>
            <div className="grid flex-1 grid-cols-8 gap-1.5">
              {b.seats.map((s) => (
                <div
                  key={s.seat_no}
                  title={s.seat_no}
                  className={
                    "flex aspect-square items-center justify-center rounded-md text-[10px] font-semibold text-white/90 " +
                    (s.booked ? "bg-[var(--g-booked)] text-muted" : GRADE_BG[b.g])
                  }
                >
                  {s.seat_no.split("-")[1]}
                </div>
              ))}
            </div>
          </div>
        ))}
      </div>

      <div className="mt-5 flex flex-wrap gap-4 text-[13px] text-ink/70">
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-[var(--g-vip)]" />VIP
        </span>
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-[var(--g-r)]" />R석
        </span>
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-[var(--g-s)]" />S석
        </span>
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-[var(--g-booked)]" />매진
        </span>
      </div>

      <a
        href={`${bookingUrl()}/reserve/${params.id}`}
        className="mt-5 block rounded-xl bg-primary py-3.5 text-center text-[15px] font-extrabold text-white hover:bg-primary-dark"
      >
        좌석 선택하고 예매하기 →
      </a>
      <p className="mt-2.5 text-center text-xs text-muted">
        예매(좌석 선점·결제)는 안전한 서버 예매 페이지에서 진행됩니다.
      </p>
      <a href="/" className="mt-4 inline-block text-sm text-muted hover:text-primary">
        ← 회차 목록
      </a>
    </section>
  );
}
