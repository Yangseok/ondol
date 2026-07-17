import { Card } from "@ondol/front-ui";
import { getPosts } from "@/lib/api";

export const revalidate = 60;

function ymd(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}.${String(d.getMonth() + 1).padStart(2, "0")}.${String(d.getDate()).padStart(2, "0")}`;
}

export default async function Home() {
  let rows;
  try {
    rows = (await getPosts("log")).data;
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        백엔드에서 글을 불러오지 못했습니다. blog 백엔드(:3003)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  return (
    <section>
      <header className="py-9 text-center">
        <h1 className="font-serif text-[32px] font-bold tracking-tight">로그</h1>
        <p className="mt-2 text-sm text-muted">
          서버 렌더와 헤드리스, 러스트 CMS를 만들며 남기는 기록 · 헤드리스(Next.js) 렌더
        </p>
        <div className="mx-auto mt-6 h-px w-16 bg-primary" />
      </header>
      <div className="divide-y divide-line">
        {rows.map((p) => (
          <article key={p.id} className="group py-8">
            <div className="mb-2 flex items-center gap-2.5 text-xs">
              {p.category && (
                <span className="font-mono font-bold uppercase tracking-widest text-primary">
                  {p.category}
                </span>
              )}
              <span className="text-muted [font-variant-numeric:tabular-nums]">
                {ymd(p.created_at)}
              </span>
            </div>
            <h2 className="font-serif text-[24px] font-bold leading-snug tracking-tight">
              <a href={`/post/${p.id}`} className="transition-colors group-hover:text-primary-dark">
                {p.title}
              </a>
            </h2>
            {p.summary && (
              <p className="mt-2.5 leading-7 text-ink/70">{p.summary}</p>
            )}
            <div className="mt-3.5 flex items-center gap-2 text-[13px] text-muted">
              <span className="font-semibold text-ink/60">{p.author}</span>
              <span className="text-line">·</span>
              <span>조회 {p.hit.toLocaleString("ko-KR")}</span>
              <a
                href={`/post/${p.id}`}
                className="ml-auto font-semibold text-primary opacity-0 transition-opacity group-hover:opacity-100"
              >
                읽기 →
              </a>
            </div>
          </article>
        ))}
      </div>
    </section>
  );
}
