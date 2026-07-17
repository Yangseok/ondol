import { Badge, Card } from "@ondol/front-ui";
import { getPosts } from "@/lib/api";

export const revalidate = 60;

function ymd(iso: string): string {
  const d = new Date(iso);
  return `${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

export default async function Home() {
  let rows;
  try {
    rows = (await getPosts("gd")).data;
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        백엔드에서 갤러리 글을 불러오지 못했습니다. community 백엔드(:3001)가 기동 중인지 확인하세요.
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
        {/* 갤러리 배너 */}
        <div className="flex flex-wrap items-center gap-3 rounded-card bg-gradient-to-r from-primary to-primary-dark px-5 py-4 text-white shadow-card">
          <div>
            <div className="text-lg font-extrabold tracking-tight">디자인 갤러리</div>
            <div className="text-xs opacity-80">작업물·레퍼런스·질문 · 헤드리스(Next.js) 렌더</div>
          </div>
          <div className="ml-auto flex gap-4 text-right font-mono text-[11px] leading-tight opacity-90 max-sm:hidden">
            <div>
              <div className="text-sm font-bold">{rows.length}</div>
              <div className="opacity-75">글</div>
            </div>
            <div>
              <div className="text-sm font-bold">{totalHit.toLocaleString("ko-KR")}</div>
              <div className="opacity-75">조회</div>
            </div>
          </div>
          <a
            href="#"
            className="rounded-lg bg-white px-3.5 py-1.5 text-xs font-bold text-primary-dark"
          >
            ✏ 글쓰기
          </a>
        </div>

        {/* 탭 */}
        <div className="mt-3 flex items-center gap-4 border-b border-line px-1 text-[13px]">
          <span className="-mb-px border-b-2 border-primary pb-2 font-extrabold text-primary">
            개념글
          </span>
          <span className="pb-2 text-muted">전체글</span>
          <span className="pb-2 text-muted">공지</span>
        </div>

        {/* 고밀도 갤러리 표 */}
        <Card className="mt-3 overflow-x-auto rounded-xl">
          <table className="w-full border-collapse text-[13px]">
            <thead>
              <tr className="bg-primary-soft text-[11px] text-primary-dark">
                <th className="w-12 border-b-2 border-primary px-2 py-1.5 text-center">번호</th>
                <th className="border-b-2 border-primary px-2 py-1.5 text-left">제목</th>
                <th className="w-24 border-b-2 border-primary px-2 py-1.5 text-left">작성자</th>
                <th className="w-14 border-b-2 border-primary px-2 py-1.5 text-center">날짜</th>
                <th className="w-14 border-b-2 border-primary px-2 py-1.5 text-right">조회</th>
                <th className="w-12 border-b-2 border-primary px-2 py-1.5 text-right">추천</th>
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
      </section>

      {/* 우측 레일 — 실시간 개념글 */}
      <aside className="max-lg:hidden">
        <Card className="sticky top-16 rounded-xl p-4">
          <div className="mb-3 flex items-center gap-1.5 text-[13px] font-extrabold">
            🔥 실시간 개념글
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
