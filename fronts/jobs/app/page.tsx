import { Badge, Card } from "@ondol/front-ui";
import { getJobs } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

/** 회사별 로고 톤 — 로고 이미지 업로드 전 플레이스홀더 */
const LOGO_TONES = [
  "bg-blue-100 text-blue-700",
  "bg-emerald-100 text-emerald-700",
  "bg-amber-100 text-amber-700",
  "bg-rose-100 text-rose-700",
  "bg-violet-100 text-violet-700",
];

/** 현재 필터를 보존하며 한 축만 바꾸는 링크 (D-128) */
function filterHref(base: { cat: string; region: string; career: string }, patch: Partial<typeof base>): string {
  const merged = { ...base, ...patch };
  const qs = new URLSearchParams();
  if (merged.cat) qs.set("cat", merged.cat);
  if (merged.region) qs.set("region", merged.region);
  if (merged.career) qs.set("career", merged.career);
  const s = qs.toString();
  return s ? `/?${s}` : "/";
}

export default async function Home({
  searchParams,
}: {
  searchParams: { cat?: string; region?: string; career?: string };
}) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  const cat = searchParams.cat ?? "";
  const region = searchParams.region ?? "";
  const career = searchParams.career ?? "";
  const cur = { cat, region, career };
  let rows;
  try {
    // 구조화 검색(D-128) — 직무·지역·경력 고급 필터를 사이트 도메인 테이블에서.
    rows = await getJobs(cat, region, career);
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        {tr.err_load}
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  // 필터 칩은 전체 기준으로 고정(선택 시에도 다른 칩 노출)
  const ALL_CATS = ["개발", "디자인", "마케팅", "기획"];
  const ALL_REGIONS = ["서울", "판교"];

  return (
    <section>
      <div className="pb-1 pt-2">
        <h1 className="text-[24px] font-extrabold tracking-tight">{tr.title}</h1>
        <p className="mt-1 text-sm text-muted">
          {tr.sub(rows.length, cat)}
        </p>
      </div>

      {/* 동작하는 직무 필터 칩 (D-114) — ?cat= */}
      <div className="mt-3 flex flex-wrap gap-1.5">
        <a href={filterHref(cur, { cat: "" })}>
          <Badge variant={cat ? "outline" : "default"} className={cat ? "bg-paper" : ""}>
            {tr.chip_all}
          </Badge>
        </a>
        {ALL_CATS.map((c) => (
          <a key={c} href={filterHref(cur, { cat: c })}>
            <Badge variant={cat === c ? "default" : "outline"} className={cat === c ? "" : "bg-paper"}>
              {tr.cats[c] ?? c}
            </Badge>
          </a>
        ))}
      </div>

      {/* 고급 필터: 지역 + 경력 (D-128) — 구조화 도메인 테이블 기반 */}
      <div className="mt-2 flex flex-wrap items-center gap-1.5">
        <span className="mr-1 text-[11px] font-bold uppercase tracking-wider text-muted">
          {tr.region_label}
        </span>
        <a href={filterHref(cur, { region: "" })}>
          <Badge variant={region ? "outline" : "soft"} className={region ? "bg-paper" : ""}>
            {tr.chip_all}
          </Badge>
        </a>
        {ALL_REGIONS.map((r) => (
          <a key={r} href={filterHref(cur, { region: r })}>
            <Badge variant={region === r ? "default" : "outline"} className={region === r ? "" : "bg-paper"}>
              {tr.regions[r] ?? r}
            </Badge>
          </a>
        ))}
        <a href={filterHref(cur, { career: career === "신입가능" ? "" : "신입가능" })} className="ml-2">
          <Badge variant={career === "신입가능" ? "default" : "outline"} className={career === "신입가능" ? "" : "bg-paper"}>
            {tr.career_new}
          </Badge>
        </a>
      </div>

      {/* 공고 카드 */}
      <ul className="mt-4 flex flex-col gap-2.5">
        {rows.map((j, i) => (
          <li key={j.id}>
            <a
              href={`/post/${j.id}`}
              className="group flex items-center gap-3.5 rounded-xl border border-line bg-paper px-4 py-4 shadow-card transition-all hover:-translate-y-px hover:border-primary hover:shadow-lift"
            >
              <span
                className={`flex h-11 w-11 flex-none items-center justify-center rounded-xl text-lg font-extrabold ${LOGO_TONES[i % LOGO_TONES.length]}`}
              >
                {j.company.slice(0, 1) || j.title.slice(0, 1)}
              </span>
              <span className="min-w-0 flex-1">
                <span className="block text-[16px] font-bold tracking-tight group-hover:text-primary">
                  {j.title}
                </span>
                <span className="mt-0.5 block truncate text-[13px] text-muted">
                  {[j.company, j.location, j.career, j.salary].filter(Boolean).join(" · ")}
                </span>
              </span>
              {j.category && <Badge className="flex-none">{j.category}</Badge>}
              <span className="flex-none text-[13px] font-bold text-primary">{tr.apply_arrow}</span>
            </a>
          </li>
        ))}
      </ul>
      {rows.length === 0 && (
        <p className="mt-8 text-center text-sm text-muted">{tr.chip_all} · 0</p>
      )}
    </section>
  );
}
