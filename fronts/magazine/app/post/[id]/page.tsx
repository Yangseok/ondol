import { getPost } from "@/lib/api";
import { cookies } from "next/headers";
import type { Metadata } from "next";
import { excerpt, pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

// 동적 SEO 메타 (D-125) — fetch는 ISR 캐시로 중복 제거된다.
export async function generateMetadata({ params }: { params: { id: string } }): Promise<Metadata> {
  try {
    const { data } = await getPost(params.id);
    const description = excerpt(data.content);
    return {
      title: data.title,
      description,
      openGraph: { title: data.title, description, type: "article" },
    };
  } catch {
    return {};
  }
}

export default async function PostPage({ params }: { params: { id: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let d;
  let comments: { id: number; author?: string; content: string; created_at: string }[] = [];
  try {
    const res = await getPost(params.id);
    d = res.data;
    comments = res.comments ?? [];
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        {tr.err_load}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <article className="mx-auto max-w-2xl py-8">
      <span className="font-mono text-[11px] font-extrabold uppercase tracking-[.14em] text-primary">
        {tr.section}
      </span>
      <h1 className="mt-2 font-serif text-[32px] font-bold leading-[1.18] tracking-tight">
        {d.title}
      </h1>
      <div className="mt-3 flex items-center gap-2 text-[13px] text-muted">
        <span className="font-semibold text-ink/70">{d.author}</span>
        <span>·</span>
        <span>{new Date(d.created_at).toLocaleDateString(lang)}</span>
        <span>·</span>
        <span>{tr.hits} {d.hit.toLocaleString()}</span>
      </div>
      <div className="my-6 h-[3px] w-14 bg-ink" />
      <div className="whitespace-pre-wrap font-serif text-[18px] leading-[1.9] text-ink/90">
        {d.content}
      </div>
      {/* 댓글 (D-120) */}
      <section className="mt-10 border-t border-line pt-6">
        <h2 className="mb-4 font-serif text-lg font-bold text-ink">
          {tr.comments} <span className="text-muted">{comments.length}</span>
        </h2>
        {comments.length === 0 ? (
          <p className="text-sm text-muted">{tr.no_comments}</p>
        ) : (
          <ul className="flex flex-col gap-4">
            {comments.map((c) => (
              <li key={c.id} className="border-b border-line/60 pb-4 last:border-0">
                <div className="mb-1 flex items-center gap-2 text-xs text-muted">
                  <span className="font-semibold text-ink/70">{c.author ?? "Guest"}</span>
                  <span>·</span>
                  <span>{new Date(c.created_at).toLocaleDateString(lang)}</span>
                </div>
                <p className="whitespace-pre-wrap text-[15px] leading-7 text-ink/90">{c.content}</p>
              </li>
            ))}
          </ul>
        )}
      </section>
      <div className="mt-8 border-t border-line pt-5">
        <a href="/" className="text-sm font-semibold text-primary hover:text-primary-dark">
          {tr.to_list}
        </a>
      </div>
    </article>
  );
}
