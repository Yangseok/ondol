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

export default async function EventPage({ params }: { params: { id: string } }) {
  let seats;
  let ev;
  try {
    const [seatList, events] = await Promise.all([getSeats(params.id), getEvents()]);
    seats = seatList.data;
    ev = events.data.find((e) => String(e.id) === params.id);
  } catch (e) {
    return (
      <div className="err">
        좌석 정보를 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }

  // 등급별로 묶는다.
  const bands = GRADE_ORDER.map((g) => ({
    g,
    seats: seats.filter((s) => grade(s.seat_no) === g),
  })).filter((b) => b.seats.length > 0);

  return (
    <section className="seatwrap">
      <div className="evtitle">
        <h1>{ev?.title ?? "좌석 선택"}</h1>
        {ev && (
          <p>
            {ev.venue} · {won(ev.price)}원
          </p>
        )}
      </div>

      <div className="stage">STAGE</div>

      {bands.map((b) => (
        <div className="band" key={b.g}>
          <span className="gl">{GRADE_LABEL[b.g]}</span>
          <div className="seats">
            {b.seats.map((s) => (
              <div
                key={s.seat_no}
                className={`seat ${s.booked ? "booked" : b.g}`}
                title={s.seat_no}
              >
                {s.seat_no.split("-")[1]}
              </div>
            ))}
          </div>
        </div>
      ))}

      <div className="legend">
        <span className="li">
          <span className="sw" style={{ background: "var(--g-vip)" }} />
          VIP
        </span>
        <span className="li">
          <span className="sw" style={{ background: "var(--g-r)" }} />R석
        </span>
        <span className="li">
          <span className="sw" style={{ background: "var(--g-s)" }} />S석
        </span>
        <span className="li">
          <span className="sw" style={{ background: "var(--g-booked)" }} />
          매진
        </span>
      </div>

      <a className="book" href={`${bookingUrl()}/reserve/${params.id}`}>
        좌석 선택하고 예매하기 →
      </a>
      <p className="note">예매(좌석 선점·결제)는 안전한 서버 예매 페이지에서 진행됩니다.</p>
      <a className="back" href="/">
        ← 회차 목록
      </a>
    </section>
  );
}
