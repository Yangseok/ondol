import { Badge, Card } from "@ondol/front-ui";
import { getPosts } from "@/lib/api";

export const revalidate = 60;

/** 회사별 로고 톤 — 로고 이미지 업로드 전 플레이스홀더 */
const LOGO_TONES = [
  "bg-blue-100 text-blue-700",
  "bg-emerald-100 text-emerald-700",
  "bg-amber-100 text-amber-700",
  "bg-rose-100 text-rose-700",
  "bg-violet-100 text-violet-700",
];

export default async function Home() {
  let rows;
  try {
    rows = (await getPosts("jobs")).data;
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        백엔드에서 공고를 불러오지 못했습니다. jobs 백엔드(:3007)가 기동 중인지 확인하세요.
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  const cats = [...new Set(rows.map((p) => p.category).filter(Boolean))];

  return (
    <section>
      <div className="pb-1 pt-2">
        <h1 className="text-[24px] font-extrabold tracking-tight">채용 공고</h1>
        <p className="mt-1 text-sm text-muted">
          지금 뽑는 포지션 {rows.length}개 · 헤드리스(Next.js) 렌더
        </p>
      </div>

      {/* 필터 칩 */}
      <div className="mt-3 flex flex-wrap gap-1.5">
        <Badge variant="default">전체</Badge>
        {cats.map((c) => (
          <Badge key={c} variant="outline" className="bg-paper">
            {c}
          </Badge>
        ))}
        <Badge variant="outline" className="bg-paper">
          신입가능
        </Badge>
        <Badge variant="outline" className="bg-paper">
          정규직
        </Badge>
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
                <span className="flex-none text-[13px] font-bold text-primary">지원 →</span>
              </a>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
