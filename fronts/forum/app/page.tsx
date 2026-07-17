import { cookies } from "next/headers";
import { Badge, Button, Card } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";
import { getPosts } from "@/lib/api";

export const revalidate = 60;

function ymd(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}.${String(d.getMonth() + 1).padStart(2, "0")}.${String(d.getDate()).padStart(2, "0")}`;
}

export default async function Home() {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let rows;
  try {
    rows = (await getPosts("ask")).data;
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
      <Card className="mt-3 divide-y divide-line overflow-hidden rounded-xl p-0">
        {rows.map((p) => {
          const isSolved = p.category === "해결됨";
          return (
            <div
              key={p.id}
              className={
                "flex items-center gap-3.5 px-4 py-3.5 transition-colors hover:bg-primary-soft/50 " +
                (isSolved ? "bg-emerald-50/40" : "")
              }
            >
              <span className="flex h-9 w-9 flex-none items-center justify-center rounded-full bg-primary-soft text-sm font-extrabold text-primary-dark">
                {p.author.slice(0, 1)}
              </span>
              <div className="min-w-0 flex-1">
                <a
                  href={`/post/${p.id}`}
                  className="text-[15px] font-bold tracking-tight hover:text-primary"
                >
                  {isSolved && <span className="font-black text-emerald-600">✓ </span>}
                  {p.title}
                </a>
                <div className="mt-0.5 flex flex-wrap items-center gap-1.5 text-xs text-muted">
                  {p.category && !isSolved && <Badge className="px-2 text-[11px]">{p.category}</Badge>}
                  <span>{p.author}</span>
                  <span className="text-line">·</span>
                  <span>{ymd(p.created_at)}</span>
                  {p.comment_count > 0 && (
                    <>
                      <span className="text-line">·</span>
                      <span>💬 {p.comment_count}</span>
                    </>
                  )}
                </div>
              </div>
              <div className="flex flex-none flex-col items-end gap-0.5 [font-variant-numeric:tabular-nums]">
                <span className="text-[13px] font-extrabold text-primary">▲ {p.likes}</span>
                <span className="text-[11px] text-muted">{p.hit}</span>
              </div>
            </div>
          );
        })}
      </Card>
    </section>
  );
}
