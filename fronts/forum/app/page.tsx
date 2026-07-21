import { cookies } from "next/headers";
import { Badge, Button, Card, Pager } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";
import { getPosts } from "@/lib/api";
import BoardTabs from "@/app/BoardTabs";
import ThreadList from "@/app/ThreadList";

export const revalidate = 60;

export default async function Home({ searchParams }: { searchParams: { page?: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  const pg = Math.max(1, parseInt(searchParams.page ?? "1", 10) || 1);
  let rows;
  let paging;
  try {
    const list = await getPosts("ask", "", pg);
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
  const solved = rows.filter((p) => p.category === "해결됨").length;

  return (
    <section>
      {/* 포럼 스위처 (D-120) — 시드된 ask/dev 모두 도달 가능 */}
      <div className="mb-3">
        <BoardTabs active="ask" lang={lang} />
      </div>
      {/* 배너 */}
      <div className="flex flex-wrap items-center gap-3 rounded-card bg-gradient-to-r from-primary to-primary-dark px-5 py-4 text-white shadow-card">
        <div>
          <div className="text-lg font-extrabold tracking-tight">{tr.banner_title}</div>
          <div className="text-xs opacity-85">
            {tr.banner_desc}
          </div>
        </div>
        <div className="ml-auto font-mono text-[11px] opacity-90 max-sm:hidden">
          {tr.stats(rows.length, solved)}
        </div>
        <Button href="#" size="sm" className="bg-white text-primary-dark hover:bg-white/90">
          {tr.ask}
        </Button>
      </div>

      {/* 필터 칩 */}
      <div className="mt-3 flex gap-1.5">
        <Badge variant="default">{tr.chip_all}</Badge>
        <Badge variant="outline">{tr.chip_q}</Badge>
        <Badge variant="outline">{tr.chip_a}</Badge>
        <Badge variant="outline">{tr.chip_solved}</Badge>
      </div>

      {/* 스레드 카드 */}
      <ThreadList rows={rows} />
      {/* 페이지네이션 (D-125) */}
      <Pager
        page={paging.page}
        perPage={paging.per_page}
        total={paging.total}
        href={(n) => (n > 1 ? `/?page=${n}` : "/")}
      />
    </section>
  );
}
