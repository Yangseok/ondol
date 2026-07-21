import { Badge, Card, Pager } from "@ondol/front-ui";
import { getPosts } from "@/lib/api";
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

export default async function Home({
  searchParams,
}: {
  searchParams: { cat?: string; page?: string };
}) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  const cat = searchParams.cat ?? "";
  const pg = Math.max(1, parseInt(searchParams.page ?? "1", 10) || 1);
  let rows;
  let paging;
  try {
    const list = await getPosts("jobs", cat, pg);
    rows = list.data;
    paging = list.page;
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        {tr.err_load}
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  // 필터 칩은 전체 직무 기준으로 고정(선택 시에도 다른 칩 노출)
  const ALL_CATS = ["개발", "디자인", "마케팅", "기획"];

  return (
    <section>
      <div className="pb-1 pt-2">
        <h1 className="text-[24px] font-extrabold tracking-tight">{tr.title}</h1>
        <p className="mt-1 text-sm text-muted">
          {tr.sub(rows.length, cat)}
        </p>
      </div>

      {/* 동작하는 직무 필터 칩 (D-114) — ?cat= 링크 */}
      <div className="mt-3 flex flex-wrap gap-1.5">
        <a href="/">
          <Badge variant={cat ? "outline" : "default"} className={cat ? "bg-paper" : ""}>
            {tr.chip_all}
          </Badge>
        </a>
        {ALL_CATS.map((c) => (
          <a key={c} href={`/?cat=${encodeURIComponent(c)}`}>
            <Badge variant={cat === c ? "default" : "outline"} className={cat === c ? "" : "bg-paper"}>
              {tr.cats[c] ?? c}
            </Badge>
          </a>
        ))}
      </div>

      {/* 공고 카드 */}
      <ul className="mt-4 flex flex-col gap-2.5">
        {rows.map((p, i) => {
          const company = p.summary.split(" · ")[0] ?? "";
          return (
            <li key={p.id}>
              <a
                href={`/post/${p.id}`}
                className="group flex items-center gap-3.5 rounded-xl border border-line bg-paper px-4 py-4 shadow-card transition-all hover:-translate-y-px hover:border-primary hover:shadow-lift"
              >
                <span
                  className={`flex h-11 w-11 flex-none items-center justify-center rounded-xl text-lg font-extrabold ${LOGO_TONES[i % LOGO_TONES.length]}`}
                >
                  {company.slice(0, 1) || p.title.slice(0, 1)}
                </span>
                <span className="min-w-0 flex-1">
                  <span className="block text-[16px] font-bold tracking-tight group-hover:text-primary">
                    {p.title}
                  </span>
                  {p.summary && (
                    <span className="mt-0.5 block truncate text-[13px] text-muted">
                      {p.summary}
                    </span>
                  )}
                </span>
                {p.category && <Badge className="flex-none">{p.category}</Badge>}
                <span className="flex-none text-[13px] font-bold text-primary">{tr.apply_arrow}</span>
              </a>
            </li>
          );
        })}
      </ul>
      {/* 페이지네이션 (D-125) — 직무 필터(cat) 보존 */}
      <Pager
        page={paging.page}
        perPage={paging.per_page}
        total={paging.total}
        href={(n) => {
          const qs = new URLSearchParams();
          if (cat) qs.set("cat", cat);
          if (n > 1) qs.set("page", String(n));
          const s = qs.toString();
          return s ? `/?${s}` : "/";
        }}
      />
    </section>
  );
}
