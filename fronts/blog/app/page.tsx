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

// 블로그 카테고리 아카이브 (D-130) — 시드 카테고리(개발/디자인/회고)
const CATS = ["개발", "디자인", "회고"];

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
    const list = await getPosts("log", cat, pg);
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
  return (
    <section>
      <header className="py-9 text-center">
        <h1 className="font-serif text-[32px] font-bold tracking-tight">{tr.masthead}</h1>
        <p className="mt-2 text-sm text-muted">
          {cat || tr.tagline}
        </p>
        {/* 카테고리 아카이브 내비 (D-130) */}
        <nav className="mt-5 flex flex-wrap justify-center gap-x-4 gap-y-1 text-[13px]">
          <a href="/" className={cat ? "text-muted hover:text-primary" : "font-bold text-primary"}>
            {tr.all_posts}
          </a>
          {CATS.map((c) => (
            <a
              key={c}
              href={`/?cat=${encodeURIComponent(c)}`}
              className={cat === c ? "font-bold text-primary" : "text-muted hover:text-primary"}
            >
              {c}
            </a>
          ))}
        </nav>
        <div className="mx-auto mt-6 h-px w-16 bg-primary" />
      </header>
      <div className="divide-y divide-line">
        {rows.map((p) => (
          <article key={p.id} className={`group py-8 ${p.cover_image ? "sm:flex sm:items-start sm:gap-6" : ""}`}>
            {p.cover_image && (
              <a href={`/post/${p.id}`} className="mb-4 block sm:order-2 sm:mb-0 sm:w-[210px] sm:flex-none" tabIndex={-1} aria-hidden>
                {/* eslint-disable-next-line @next/next/no-img-element */}
                <img
                  src={assetUrl(p.cover_image)}
                  alt=""
                  className="aspect-[4/3] w-full rounded-lg object-cover transition-[filter] duration-200 group-hover:saturate-[1.08]"
                  loading="lazy"
                />
              </a>
            )}
            <div className={p.cover_image ? "min-w-0 flex-1" : undefined}>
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
              <span>{tr.hits} {p.hit.toLocaleString()}</span>
              <a
                href={`/post/${p.id}`}
                className="ml-auto font-semibold text-primary opacity-0 transition-opacity group-hover:opacity-100"
              >
                {tr.read}
              </a>
            </div>
            </div>
          </article>
        ))}
      </div>
      {rows.length === 0 && (
        <p className="py-12 text-center text-sm text-muted">{tr.all_posts} · 0</p>
      )}
      {/* 페이지네이션 (D-125) — 카테고리(cat) 보존 (D-130) */}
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
