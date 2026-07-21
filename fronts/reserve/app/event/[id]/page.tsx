import { assetUrl, getEvents, getSeats, getDays, bookingUrl } from "@/lib/api";
import { cookies } from "next/headers";
import type { Metadata } from "next";
import { pickLang, type Lang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 30;

// 동적 SEO 메타 (D-125) — 회차 목록(ISR 캐시 공유)에서 해당 회차를 찾는다
export async function generateMetadata({ params }: { params: { id: string } }): Promise<Metadata> {
  try {
    const ev = (await getEvents()).data.find((e) => String(e.id) === params.id);
    if (!ev) return {};
    const description = [ev.venue, ev.starts_at ? new Date(ev.starts_at).toLocaleDateString() : ""]
      .filter(Boolean)
      .join(" · ");
    return { title: ev.title, description, openGraph: { title: ev.title, description } };
  } catch {
    return {};
  }
}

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
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let ev;
  try {
    ev = (await getEvents()).data.find((e) => String(e.id) === params.id);
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        {tr.err_ev}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  if (!ev) {
    return <div className="rounded-card border border-line bg-paper p-6 text-muted">{tr.no_ev}</div>;
  }
  return ev.kind === "stay" ? (
    <StayView lang={lang} id={params.id} title={ev.title} venue={ev.venue} price={ev.price} checkIn={searchParams.in} />
  ) : ev.capacity != null ? (
    <QtyView lang={lang} id={params.id} ev={ev} />
  ) : (
    <SeatView lang={lang} id={params.id} title={ev.title} venue={ev.venue} price={ev.price} />
  );
}

// ── ① 기간형(숙박, D-113): 달력 range 선택(쿼리 파라미터 기반 — JS 불필요) ──
async function StayView({
  lang,
  id,
  title,
  venue,
  price,
  checkIn,
}: {
  lang: Lang;
  id: string;
  title: string;
  venue: string;
  price: number;
  checkIn?: string;
}) {
  const tr = t(lang);
  const { data: days, capacity } = await getDays(id);
  const cap = capacity ?? 0;
  const nights = (a: string, b: string) =>
    Math.round((Date.parse(b) - Date.parse(a)) / 86400000);

  return (
    <section className="mx-auto max-w-xl">
      <div className="text-center">
        <h1 className="text-[22px] font-extrabold tracking-tight">{title}</h1>
        <p className="mt-1 text-[13px] text-muted">
          {tr.stay_meta(venue, won(price), cap)}
        </p>
      </div>

      <p className="mt-5 text-center text-[13px] text-muted">
        {checkIn ? (
          <>
            {tr.pick_in_label} <b className="text-primary-dark">{checkIn}</b> {tr.pick_out}
          </>
        ) : (
          tr.pick_in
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
              title={checkIn && afterIn ? tr.nights(nights(checkIn, d.day)) : d.day}
              className={cls}
            >
              {d.dnum}
            </a>
          ) : (
            <div key={d.day} title={`${d.day} ${tr.full}`} className={cls}>
              {d.dnum}
            </div>
          );
        })}
      </div>

      <div className="mt-4 flex flex-wrap justify-center gap-4 text-[13px] text-ink/70">
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-primary-soft" />{tr.lg_free}
        </span>
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-primary" />{tr.lg_in}
        </span>
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-[var(--g-booked)]" />{tr.lg_full}
        </span>
      </div>

      <p className="mt-3 text-center text-xs text-muted">
        {tr.stay_note}
      </p>
      <a href="/" className="mt-4 inline-block text-sm text-muted hover:text-primary">
        {tr.back_events}
      </a>
    </section>
  );
}

// ── ② 정원형(여행/클래스): 잔여 + 서버 flow 핸드오프 ──
function QtyView({
  lang,
  id,
  ev,
}: {
  lang: Lang;
  id: string;
  ev: { title: string; venue: string; price: number; remaining: number; total: number; starts_at: string | null };
}) {
  const tr = t(lang);
  const d = ev.starts_at ? new Date(ev.starts_at) : null;
  return (
    <section className="mx-auto max-w-md text-center">
      <div
        className="aspect-video rounded-card bg-cover bg-center shadow-card"
        style={{ backgroundImage: `url(${assetUrl("/themes/reserve/assets/photos/tour.webp")})` }}
      />
      <h1 className="mt-5 text-[22px] font-extrabold tracking-tight">{ev.title}</h1>
      <p className="mt-1 text-[13px] text-muted">
        {d && `${d.getMonth() + 1}.${d.getDate()} ${tr.departs} · `}
        {tr.qty_meta(ev.venue, won(ev.price))}
      </p>
      <div className="mt-5 rounded-card border border-line bg-paper p-5 shadow-card">
        <div className="text-3xl font-extrabold [font-variant-numeric:tabular-nums]">
          {ev.remaining}
          <span className="text-sm font-medium text-muted"> / {ev.total}{tr.seats_unit}</span>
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
        {tr.qty_cta}
      </a>
      <a href="/" className="mt-4 inline-block text-sm text-muted hover:text-primary">
        {tr.back_events}
      </a>
    </section>
  );
}

// ── ③ 좌석형(공연/경기): 등급색 좌석맵 ──
async function SeatView({
  lang,
  id,
  title,
  venue,
  price,
}: {
  lang: Lang;
  id: string;
  title: string;
  venue: string;
  price: number;
}) {
  const tr = t(lang);
  const seatList = await getSeats(id);
  const seats = seatList.data;
  const bands = GRADE_ORDER.map((g) => ({
    g,
    seats: seats.filter((s) => grade(s.seat_no) === g),
  })).filter((b) => b.seats.length > 0);
  // 등급별 가격 (D-118) — API grades 맵(키는 대문자 등급), 없으면 기본가
  const gradePrice = (g: string) =>
    seatList.grades?.[g.toUpperCase()] ?? seatList.base_price ?? price;

  return (
    <section className="mx-auto max-w-xl">
      <div className="text-center">
        <h1 className="text-[22px] font-extrabold tracking-tight">{title}</h1>
        <p className="mt-1 text-[13px] text-muted">
          {tr.seat_meta(venue, won(price))}
        </p>
      </div>

      <div className="mt-5 rounded-t-3xl rounded-b-md bg-gradient-to-b from-[#20242c] to-[#2f343d] py-2.5 text-center font-mono text-xs tracking-[.4em] text-white/80">
        STAGE
      </div>

      <div className="mt-4 flex flex-col gap-2">
        {bands.map((b) => (
          <div key={b.g} className="flex items-center gap-2.5">
            <span className="w-16 flex-none font-mono text-xs font-extrabold text-muted">
              {GRADE_LABEL[b.g]}
              <span className="block text-[10px] font-semibold text-muted/80 [font-variant-numeric:tabular-nums]">
                {won(gradePrice(b.g))}
              </span>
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
          <i className="h-3 w-3 rounded bg-[var(--g-vip)]" />{tr.grade_vip}
        </span>
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-[var(--g-r)]" />{tr.grade_r}
        </span>
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-[var(--g-s)]" />{tr.grade_s}
        </span>
        <span className="flex items-center gap-1.5">
          <i className="h-3 w-3 rounded bg-[var(--g-booked)]" />매진
        </span>
      </div>

      <a
        href={`${bookingUrl()}/reserve/${id}`}
        className="mt-5 block rounded-xl bg-primary py-3.5 text-center text-[15px] font-extrabold text-white hover:bg-primary-dark"
      >
        {tr.seat_cta}
      </a>
      <p className="mt-2.5 text-center text-xs text-muted">
        {tr.seat_note}
      </p>
      <a href="/" className="mt-4 inline-block text-sm text-muted hover:text-primary">
        {tr.back_events}
      </a>
    </section>
  );
}
