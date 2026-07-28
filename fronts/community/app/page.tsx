import { cookies } from "next/headers";
import { Badge, Card, Pager } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";
import { getPosts } from "@/lib/api";
import { t } from "@/lib/i18n";
import BoardTabs from "@/app/BoardTabs";

export const revalidate = 60;

function ymd(iso: string): string {
  const d = new Date(iso);
  return `${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

export default async function Home({ searchParams }: { searchParams: { page?: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  const pg = Math.max(1, parseInt(searchParams.page ?? "1", 10) || 1);
  let rows;
  let paging;
  try {
    const list = await getPosts("gd", "", pg);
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
  const hot = [...rows].sort((a, b) => b.likes - a.likes).slice(0, 4);
  const totalHit = rows.reduce((s, p) => s + p.hit, 0);

  return (
    <div className="grid gap-4 lg:grid-cols-[1fr_260px]">
      <section>
        {/* 갤러리 스위처 (D-120) — 시드된 gd/talk 모두 도달 가능 */}
        <div className="mb-3">
          <BoardTabs active="gd" lang={lang} />
        </div>
        {/* 갤러리 배너 */}
        <div className="flex flex-wrap items-center gap-3 rounded-card bg-gradient-to-r from-primary to-primary-dark px-5 py-4 text-white shadow-card">
          <div>
            <div className="text-lg font-extrabold tracking-tight">{tr.banner_title}</div>
            <div className="text-xs opacity-80">{tr.banner_desc}</div>
          </div>
          <div className="ml-auto flex gap-4 text-right font-mono text-[11px] leading-tight opacity-90 max-sm:hidden">
            <div>
              <div className="text-sm font-bold">{rows.length}</div>
              <div className="opacity-75">{tr.unit_posts}</div>
            </div>
            <div>
              <div className="text-sm font-bold">{totalHit.toLocaleString()}</div>
              <div className="opacity-75">{tr.unit_hits}</div>
            </div>
          </div>
          {/* 목적지가 없는 장식용 CTA다 (D-166). `href="#"` 앵커는 스크린리더에 링크로
              알려지지만 어디로도 가지 않는다 — 없는 주소를 지어내는 대신 의미에 맞는
              요소로 바꾼다. 서버 flow 핸드오프(D-121)가 이 자리에 붙으면 링크로 되돌린다. */}
          <button
            type="button"
            className="rounded-lg bg-white px-3.5 py-1.5 text-xs font-bold text-primary-dark"
          >
            {tr.write}
          </button>
        </div>

        {/* 탭 */}
        <div className="mt-3 flex items-center gap-4 border-b border-line px-1 text-[13px]">
          <span className="-mb-px border-b-2 border-primary pb-2 font-extrabold text-primary">
            {tr.tab_best}
          </span>
          <span className="pb-2 text-muted">{tr.tab_all}</span>
          <span className="pb-2 text-muted">{tr.tab_notice}</span>
        </div>

        {/* 고밀도 갤러리 표 */}
        <Card className="mt-3 overflow-x-auto rounded-xl">
          <table className="w-full border-collapse text-[13px]">
            <thead>
              <tr className="bg-primary-soft text-[11px] text-primary-dark">
                <th className="w-12 border-b-2 border-primary px-2 py-1.5 text-center">
                  {tr.th_no}
                </th>
                <th className="border-b-2 border-primary px-2 py-1.5 text-left">{tr.th_title}</th>
                <th className="w-24 border-b-2 border-primary px-2 py-1.5 text-left">
                  {tr.th_author}
                </th>
                <th className="w-14 border-b-2 border-primary px-2 py-1.5 text-center">
                  {tr.th_date}
                </th>
                <th className="w-14 border-b-2 border-primary px-2 py-1.5 text-right">
                  {tr.th_hits}
                </th>
                <th className="w-12 border-b-2 border-primary px-2 py-1.5 text-right">
                  {tr.th_likes}
                </th>
              </tr>
            </thead>
            <tbody className="[font-variant-numeric:tabular-nums]">
              {rows.map((p) => {
                const isHot = p.likes >= 10;
                return (
                  <tr
                    key={p.id}
                    className={
                      "border-b border-line/60 last:border-0 hover:bg-primary-soft/60 " +
                      (isHot ? "bg-orange-50/70" : "")
                    }
                  >
                    <td className="px-2 py-[7px] text-center text-xs text-muted">
                      {isHot ? "🔥" : p.id}
                    </td>
                    <td className="px-2 py-[7px]">
                      {p.category && (
                        <Badge variant="soft" className="mr-1.5 px-1.5 text-[11px]">
                          {p.category}
                        </Badge>
                      )}
                      <a
                        href={`/post/${p.id}`}
                        className={"hover:text-primary hover:underline " + (isHot ? "font-bold" : "")}
                      >
                        {p.title}
                      </a>
                      {p.comment_count > 0 && (
                        <span className="ml-1 font-bold text-hot">[{p.comment_count}]</span>
                      )}
                    </td>
                    <td className="px-2 py-[7px] text-xs text-muted">{p.author}</td>
                    <td className="px-2 py-[7px] text-center text-xs text-muted/80">
                      {ymd(p.created_at)}
                    </td>
                    <td className="px-2 py-[7px] text-right text-xs text-muted">{p.hit}</td>
                    <td className="px-2 py-[7px] text-right text-xs font-extrabold text-hot">
                      {p.likes}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </Card>
        {/* 페이지네이션 (D-125) — 코어 목록 API의 total/per_page 소비 */}
        <Pager
          page={paging.page}
          perPage={paging.per_page}
          total={paging.total}
          href={(n) => (n > 1 ? `/?page=${n}` : "/")}
        />
      </section>

      {/* 우측 레일 — 실시간 개념글 */}
      <aside className="max-lg:hidden">
        <Card className="sticky top-16 rounded-xl p-4">
          <div className="mb-3 flex items-center gap-1.5 text-[13px] font-extrabold">
            {tr.realtime}
          </div>
          <ol className="flex flex-col gap-2.5">
            {hot.map((p, i) => (
              <li key={p.id} className="flex items-start gap-2 text-[13px] leading-snug">
                <span
                  className={
                    "mt-0.5 font-mono text-[11px] font-bold " +
                    (i === 0 ? "text-hot" : "text-muted")
                  }
                >
                  {i + 1}
                </span>
                <a href={`/post/${p.id}`} className="line-clamp-2 hover:text-primary">
                  {p.title}
                </a>
                <span className="ml-auto whitespace-nowrap font-mono text-[11px] font-bold text-hot">
                  {p.likes}
                </span>
              </li>
            ))}
          </ol>
        </Card>
      </aside>
    </div>
  );
}
