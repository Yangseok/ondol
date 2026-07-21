import { cookies } from "next/headers";
import { notFound } from "next/navigation";
import { Badge, Card, Pager } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";
import { getPosts } from "@/lib/api";
import { t } from "@/lib/i18n";
import BoardTabs from "@/app/BoardTabs";

export const revalidate = 60;

// 커뮤니티는 갤러리(게시판) 2개를 시드한다(gd/talk). 홈은 gd, 이 라우트가 나머지를 연다 (D-120).
const BOARDS = ["gd", "talk"] as const;

function ymd(iso: string): string {
  const d = new Date(iso);
  return `${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

export default async function BoardPage({
  params,
  searchParams,
}: {
  params: { slug: string };
  searchParams: { page?: string };
}) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  if (!BOARDS.includes(params.slug as (typeof BOARDS)[number])) notFound();
  const pg = Math.max(1, parseInt(searchParams.page ?? "1", 10) || 1);
  let rows;
  let paging;
  try {
    const list = await getPosts(params.slug, "", pg);
    rows = list.data;
    paging = list.page;
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        {tr("err_load")}
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }

  return (
    <section>
      <BoardTabs active={params.slug} lang={lang} />
      <Card className="mt-3 overflow-x-auto rounded-xl">
        <table className="w-full border-collapse text-[13px]">
          <thead>
            <tr className="bg-primary-soft text-[11px] text-primary-dark">
              <th className="w-12 border-b-2 border-primary px-2 py-1.5 text-center">{tr("th_no")}</th>
              <th className="border-b-2 border-primary px-2 py-1.5 text-left">{tr("th_title")}</th>
              <th className="w-24 border-b-2 border-primary px-2 py-1.5 text-left">{tr("th_author")}</th>
              <th className="w-14 border-b-2 border-primary px-2 py-1.5 text-center">{tr("th_date")}</th>
              <th className="w-14 border-b-2 border-primary px-2 py-1.5 text-right">{tr("th_hits")}</th>
              <th className="w-12 border-b-2 border-primary px-2 py-1.5 text-right">{tr("th_likes")}</th>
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
                  <td className="px-2 py-[7px] text-center text-xs text-muted">{isHot ? "🔥" : p.id}</td>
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
                  <td className="px-2 py-[7px] text-center text-xs text-muted/80">{ymd(p.created_at)}</td>
                  <td className="px-2 py-[7px] text-right text-xs text-muted">{p.hit}</td>
                  <td className="px-2 py-[7px] text-right text-xs font-extrabold text-hot">{p.likes}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </Card>
      {/* 페이지네이션 (D-125) */}
      <Pager
        page={paging.page}
        perPage={paging.per_page}
        total={paging.total}
        href={(n) =>
          n > 1 ? `/board/${params.slug}?page=${n}` : `/board/${params.slug}`
        }
      />
    </section>
  );
}
