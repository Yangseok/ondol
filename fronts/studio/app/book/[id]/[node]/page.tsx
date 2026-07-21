import { getBook, getBookNode } from "@/lib/api";
import { cookies } from "next/headers";
import type { Metadata } from "next";
import { excerpt, pickLang, type Lang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

// 동적 SEO 메타 (D-125) — 절 제목 + 본문 발췌
export async function generateMetadata({
  params,
}: {
  params: { id: string; node: string };
}): Promise<Metadata> {
  try {
    const { data } = await getBookNode(params.id, params.node);
    const description = excerpt(data.content);
    return { title: data.title, description, openGraph: { title: data.title, description } };
  } catch {
    return {};
  }
}

export default async function ReaderPage({
  params,
}: {
  params: { id: string; node: string };
}) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let content;
  let book;
  try {
    [content, book] = await Promise.all([getBookNode(params.id, params.node), getBook(params.id)]);
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        {tr.err_node}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  const c = content.data;
  const readable = book.nodes.filter((n) => n.kind === "section" && n.has_content);
  const idx = readable.findIndex((n) => String(n.id) === params.node);
  const prev = idx > 0 ? readable[idx - 1] : null;
  const next = idx >= 0 && idx < readable.length - 1 ? readable[idx + 1] : null;
  const pct = readable.length > 0 ? Math.round(((idx + 1) / readable.length) * 100) : 0;

  return (
    <article className="mx-auto max-w-[640px]">
      {/* 진행바 */}
      <div className="mb-6 h-1 overflow-hidden rounded-full bg-line">
        <div className="h-full rounded-full bg-primary" style={{ width: `${pct}%` }} />
      </div>
      <div className="text-center text-xs text-muted">
        {book.data.title}
        {idx >= 0 && ` · ${idx + 1} / ${readable.length}`}
      </div>
      <h1 className="mt-2 text-center font-serif text-[24px] font-bold tracking-tight">
        {c.title}
      </h1>
      <div className="mt-7 whitespace-pre-wrap font-serif text-[18.5px] leading-[1.95] text-ink/90">
        {c.content}
      </div>
      <div className="mt-9 flex justify-between border-t border-line pt-5 text-sm font-semibold text-primary-dark">
        {prev ? <a href={`/book/${params.id}/${prev.id}`}>← {prev.title}</a> : <span />}
        {next ? <a href={`/book/${params.id}/${next.id}`}>{next.title} →</a> : <span />}
      </div>
      <a
        href={`/book/${params.id}`}
        className="mt-5 inline-block text-sm text-muted hover:text-primary-dark"
      >
        {tr.to_toc}
      </a>
    </article>
  );
}
