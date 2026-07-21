import { Card, Pager } from "@ondol/front-ui";
import { assetUrl, getPosts } from "@/lib/api";
import { cookies } from "next/headers";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

function ymd(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}.${String(d.getMonth() + 1).padStart(2, "0")}.${String(d.getDate()).padStart(2, "0")}`;
}

/** 유형별 자리 그라디언트 — 실제 커버 이미지 업로드 전의 편집형 플레이스홀더 */
const ART = [
  "from-rose-200 to-orange-100",
  "from-sky-200 to-indigo-100",
  "from-amber-200 to-yellow-100",
  "from-emerald-200 to-teal-100",
];

export default async function Home({ searchParams }: { searchParams: { page?: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  const pg = Math.max(1, parseInt(searchParams.page ?? "1", 10) || 1);
  let rows;
  let paging;
  try {
    const list = await getPosts("feature", "", pg);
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
  // 커버 스토리는 1페이지에서만 — 뒷 페이지는 그리드 전체 (D-125)
  const cover = pg === 1 ? rows[0] : undefined;
  const rest = pg === 1 ? rows.slice(1) : rows;

  return (
    <section>
      {/* 마스트헤드 */}
      <header className="pb-4 pt-7 text-center">
        <h1 className="font-serif text-[34px] font-bold tracking-tight">{tr.masthead}</h1>
        <p className="mt-1.5 text-[13px] text-muted">
          {tr.tagline}
        </p>
        <div className="mt-4 h-[3px] bg-ink" />
      </header>

      {/* 커버 스토리 */}
      {cover && (
        <a href={`/post/${cover.id}`} className="group mx-auto block max-w-3xl py-7 text-center">
          {cover.cover_image && (
            // eslint-disable-next-line @next/next/no-img-element
            <img
              src={assetUrl(cover.cover_image)}
              alt=""
              className="mb-5 aspect-[21/9] w-full rounded-xl object-cover shadow-card transition-[filter] duration-200 group-hover:saturate-[1.06]"
            />
          )}
          <span className="font-mono text-[11px] font-extrabold uppercase tracking-[.14em] text-primary">
            {cover.category || tr.cover_kicker}
          </span>
          <h2 className="mt-2 font-serif text-[34px] font-bold leading-[1.15] tracking-tight transition-colors group-hover:text-primary-dark">
            {cover.title}
          </h2>
          {cover.summary && (
            <p className="mx-auto mt-3 max-w-xl text-[17px] leading-7 text-ink/70">
              {cover.summary}
            </p>
          )}
          <div className="mt-3 text-xs text-muted">
            {cover.author} · {ymd(cover.created_at)} · {tr.hits} {cover.hit.toLocaleString()}
          </div>
        </a>
      )}

      {/* 그리드 */}
      <div className="grid gap-x-6 gap-y-8 border-t border-line pt-7 sm:grid-cols-2 lg:grid-cols-3">
        {rest.map((p, i) => (
          <a key={p.id} href={`/post/${p.id}`} className="group">
            {p.cover_image ? (
              // eslint-disable-next-line @next/next/no-img-element
              <img
                src={assetUrl(p.cover_image)}
                alt=""
                className="aspect-[16/10] w-full rounded-lg object-cover transition-shadow group-hover:shadow-lift"
                loading="lazy"
              />
            ) : (
              <div
                className={`aspect-[16/10] rounded-lg bg-gradient-to-br ${ART[i % ART.length]} transition-shadow group-hover:shadow-lift`}
              />
            )}
            <span className="mt-3 block font-mono text-[11px] font-extrabold uppercase tracking-[.12em] text-primary">
              {p.category}
            </span>
            <h3 className="mt-1 font-serif text-[19px] font-bold leading-snug tracking-tight transition-colors group-hover:text-primary-dark">
              {p.title}
            </h3>
            {p.summary && (
              <p className="mt-1.5 line-clamp-2 text-[13.5px] leading-6 text-ink/60">{p.summary}</p>
            )}
            <div className="mt-2 text-xs text-muted">
              {p.author} · {p.hit.toLocaleString()}
            </div>
          </a>
        ))}
      </div>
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
