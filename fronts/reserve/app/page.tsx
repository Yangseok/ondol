import { Badge, Card } from "@ondol/front-ui";
import { assetUrl, getEvents } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 30;

function fmt(iso: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  return `${d.getMonth() + 1}.${d.getDate()} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}
const won = (n: number) => n.toLocaleString("ko-KR");

export default async function Home({
  searchParams,
}: {
  searchParams: { q?: string; date?: string; guests?: string };
}) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  const filter = {
    q: searchParams.q ?? "",
    date: searchParams.date ?? "",
    guests: Math.max(1, parseInt(searchParams.guests ?? "1", 10) || 1),
  };
  let events;
  try {
    events = (await getEvents(filter)).data;
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        {tr.err_load}
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  return (
    <section>
      <h1 className="text-[24px] font-extrabold tracking-tight">{tr.title}</h1>
      <p className="mt-0.5 text-sm text-muted">{tr.sub}</p>

      {/* 여행형 검색 (D-118) — 목적지·출발일·인원. GET 폼이라 JS 불필요 */}
      <form
        method="get"
        className="mt-4 flex flex-wrap items-center gap-2 rounded-card border border-line bg-paper p-3 shadow-card"
      >
        <input
          type="text"
          name="q"
          defaultValue={filter.q}
          placeholder={tr.search_dest}
          className="min-w-[160px] flex-[2] rounded-lg border border-line px-3 py-2 text-sm"
        />
        <label className="flex items-center gap-1.5 text-[13px] text-muted">
          {tr.search_date}
          <input
            type="date"
            name="date"
            defaultValue={filter.date}
            className="rounded-lg border border-line px-2 py-1.5 text-sm text-ink"
          />
        </label>
        <label className="flex items-center gap-1.5 text-[13px] text-muted">
          {tr.search_guests}
          <input
            type="number"
            name="guests"
            min={1}
            max={99}
            defaultValue={filter.guests}
            className="w-16 rounded-lg border border-line px-2 py-1.5 text-sm text-ink"
          />
        </label>
        <button
          type="submit"
          className="rounded-lg bg-primary px-4 py-2 text-sm font-extrabold text-white hover:bg-primary-dark"
        >
          {tr.search_btn}
        </button>
        {(filter.q || filter.date || filter.guests > 1) && (
          <a href="/" className="text-sm text-muted hover:text-primary">
            {tr.search_reset}
          </a>
        )}
      </form>

      <div className="mt-5 grid gap-5 sm:grid-cols-2">
        {events.map((ev) => {
          const stay = ev.kind === "stay";
          const soldout = ev.state === "soldout" || ev.remaining <= 0;
          const ratio = ev.total > 0 ? ev.remaining / ev.total : 0;
          const photo = assetUrl(
            `/themes/reserve/assets/photos/${stay ? "stay" : ev.capacity != null ? "tour" : "concert"}.webp`,
          );
          return (
            <a
              key={ev.id}
              href={`/event/${ev.id}`}
              className="group overflow-hidden rounded-card border border-line bg-paper shadow-card transition-all hover:-translate-y-1 hover:shadow-lift"
            >
              <div
                className="aspect-video bg-[#0a2a6b] bg-cover bg-center transition-[filter] duration-200 group-hover:saturate-[1.08]"
                style={{ backgroundImage: `url(${photo})` }}
              />
              <div className="p-4">
                <div className="text-[17px] font-extrabold tracking-tight">{ev.title}</div>
                <div className="mt-0.5 text-[13px] text-muted">
                  {fmt(ev.starts_at)}
                  {ev.venue && `${ev.starts_at ? " · " : ""}${ev.venue}`}
                </div>
                <div className="mt-3 flex items-center gap-2">
                  <Badge variant={soldout ? "muted" : "soft"}>
                    {stay ? tr.badge_stay : soldout ? tr.badge_soldout : tr.badge_open}
                  </Badge>
                  <span className="text-xs text-muted [font-variant-numeric:tabular-nums]">
                    {stay ? tr.stat_stay(ev.remaining, ev.total, won(ev.price)) : tr.stat_event(ev.remaining, ev.total, won(ev.price))}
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
