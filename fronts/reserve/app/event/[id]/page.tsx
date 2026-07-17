import { getEvents, getSeats, getDays, bookingUrl } from "@/lib/api";

export const revalidate = 30;

const won = (n: number) => n.toLocaleString("ko-KR");

// ── 좌석형: seat_no 접두(VIP-/R-/S-)로 등급을 도출한다 ──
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

interface PageProps {
  params: { id: string };
  searchParams: { in?: string };
}

export default async function EventPage({ params, searchParams }: PageProps) {
  let ev;
  try {
    ev = (await getEvents()).data.find((e) => String(e.id) === params.id);
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        회차 정보를 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  if (!ev) {
    return <div className="rounded-card border border-line bg-paper p-6 text-muted">회차가 없습니다.</div>;
  }
  return ev.kind === "stay" ? (
    <StayView id={params.id} title={ev.title} venue={ev.venue} price={ev.price} checkIn={searchParams.in} />
  ) : ev.capacity != null ? (
    <QtyView id={params.id} ev={ev} />
  ) : (
    <SeatView id={params.id} title={ev.title} venue={ev.venue} price={ev.price} />
  );
}

// ── ① 기간형(숙박, D-113): 달력 range 선택(쿼리 파라미터 기반 — JS 불필요) ──
async function StayView({
  id,
  title,
  venue,
  price,
  checkIn,
}: {
  id: string;
  title: string;
  venue: string;
  price: number;
  checkIn?: string;
}) {
  const { data: days, capacity } = await getDays(id);
  const cap = capacity ?? 0;
  const nights = (a: string, b: string) =>
    Math.round((Date.parse(b) - Date.parse(a)) / 86400000);

  return (
    <section className="mx-auto max-w-xl">
      <div className="text-center">
        <h1 className="text-[22px] font-extrabold tracking-tight">{title}</h1>
        <p className="mt-1 text-[13px] text-muted">
          {venue} · {won(price)}원/박 · 객실 {cap}실
        </p>
      </div>

      <p className="mt-5 text-center text-[13px] text-muted">
        {checkIn ? (
          <>
            체크인 <b className="text-primary-dark">{checkIn}</b> — 체크아웃 날짜를 선택하세요
          </>
        ) : (
          "체크인 날짜를 선택하세요"
        )}
      </p>

      <div className="mt-3 grid grid-cols-7 gap-1.5 rounded-card border border-line bg-paper p-4 shadow-card sm:grid-cols-10">
        {days.map((d) => {
          const full = d.booked >= cap;
          const isIn = checkIn === d.day;
          const afterIn = checkIn && d.day > checkIn;
          // 체크인 미선택: 빈 날짜 → ?in= / 선택됨: 이후 날짜 → 서버 예약 flow 핸드오프
          const href = !checkIn
            ? full
              ? undefined
              : `?in=${d.day}`
            : afterIn
              ? `${bookingUrl()}/reserve/${id}?in=${checkIn}&out=${d.day}`
              : full
                ? undefined
                : `?in=${d.day}`;
          const cls =
            "flex aspect-square items-center justify-center rounded-md text-[12px] font-semibold " +
            (isIn
              ? "bg-primary text-white ring-2 ring-primary-dark"
              : full
                ? "bg-[var(--g-booked)] text-muted"
                : afterIn
                  ? "bg-primary-soft text-primary-dark hover:bg-primary hover:text-white"
                  : "bg-primary-soft/60 text-ink/70 hover:bg-primary-soft");
          return href ? (
            <a
              key={d.day}
              href={href}
              title={checkIn && afterIn ? `${nights(checkIn, d.day)}박 예약` : d.day}
              className={cls}
            >
              {d.dnum}
            </a>
          ) : (
            <div key={d.day} title={`${d.day} 만실`} className={cls}>
              {d.dnum}
            </div>
          );
        })}
      </div>

      <div className="mt-4 flex flex-wrap justify-center gap-4 text-[13px] text-ink/70">
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-primary-soft" />예약 가능
        </span>
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-primary" />체크인
        </span>
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-[var(--g-booked)]" />만실
        </span>
      </div>

      <p className="mt-3 text-center text-xs text-muted">
        체크아웃 날짜를 고르면 서버 예약 페이지에서 확정합니다 (60일 이내).
      </p>
      <a href="/" className="mt-4 inline-block text-sm text-muted hover:text-primary">
        ← 회차 목록
      </a>
    </section>
  );
}

// ── ② 정원형(여행/클래스): 잔여 + 서버 flow 핸드오프 ──
function QtyView({
  id,
  ev,
}: {
  id: string;
  ev: { title: string; venue: string; price: number; remaining: number; total: number; starts_at: string | null };
}) {
  const d = ev.starts_at ? new Date(ev.starts_at) : null;
  return (
    <section className="mx-auto max-w-md text-center">
      <div className="flex aspect-video items-center justify-center rounded-card bg-gradient-to-br from-[#0a2a6b] to-primary text-5xl shadow-card">
        🚌
      </div>
      <h1 className="mt-5 text-[22px] font-extrabold tracking-tight">{ev.title}</h1>
      <p className="mt-1 text-[13px] text-muted">
        {d && `${d.getMonth() + 1}.${d.getDate()} 출발 · `}
        {ev.venue} · {won(ev.price)}원
      </p>
      <div className="mt-5 rounded-card border border-line bg-paper p-5 shadow-card">
        <div className="text-3xl font-extrabold [font-variant-numeric:tabular-nums]">
          {ev.remaining}
          <span className="text-sm font-medium text-muted"> / {ev.total}석</span>
        </div>
        <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-line">
          <div
            className="h-full rounded-full bg-primary"
            style={{ width: `${ev.total > 0 ? Math.round((ev.remaining / ev.total) * 100) : 0}%` }}
          />
        </div>
      </div>
      <a
        href={`${bookingUrl()}/reserve/${id}`}
        className="mt-5 block rounded-xl bg-primary py-3.5 text-[15px] font-extrabold text-white hover:bg-primary-dark"
      >
        인원 선택하고 예약하기 →
      </a>
      <a href="/" className="mt-4 inline-block text-sm text-muted hover:text-primary">
        ← 회차 목록
      </a>
    </section>
  );
}

// ── ③ 좌석형(공연/경기): 등급색 좌석맵 ──
async function SeatView({
  id,
  title,
  venue,
  price,
}: {
  id: string;
  title: string;
  venue: string;
  price: number;
}) {
  const seats = (await getSeats(id)).data;
  const bands = GRADE_ORDER.map((g) => ({
    g,
    seats: seats.filter((s) => grade(s.seat_no) === g),
  })).filter((b) => b.seats.length > 0);

  return (
    <section className="mx-auto max-w-xl">
      <div className="text-center">
        <h1 className="text-[22px] font-extrabold tracking-tight">{title}</h1>
        <p className="mt-1 text-[13px] text-muted">
          {venue} · {won(price)}원
        </p>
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
        href={`${bookingUrl()}/reserve/${id}`}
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
