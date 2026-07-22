import { cookies } from "next/headers";
import type { Metadata } from "next";
import { Badge, Card } from "@ondol/front-ui";
import { excerpt, pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";
import { getPost } from "@/lib/api";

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
      <Card className="p-6 text-muted">
        {tr.err_load}
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  return (
    <Card className="rounded-xl p-6">
      <div className="mb-2 flex items-center gap-2">
        <Badge>{tr.detail_board}</Badge>
      </div>
      <h1 className="text-[21px] font-extrabold leading-snug tracking-tight">{d.title}</h1>
      <div className="mt-2 flex items-center gap-2.5 border-b border-line pb-4 text-xs text-muted">
        <span className="flex h-7 w-7 items-center justify-center rounded-full bg-primary-soft text-xs font-extrabold text-primary-dark">
          {d.author.slice(0, 1)}
        </span>
        {/* 작성자 → 프로필 (D-132) */}
        <a href={`/u/${encodeURIComponent(d.author)}`} className="font-semibold text-ink/80 hover:text-primary hover:underline">
          {d.author}
        </a>
        <span>·</span>
        <span>{new Date(d.created_at).toLocaleDateString(lang)}</span>
        <span>·</span>
        <span>{tr.hits} {d.hit.toLocaleString()}</span>
      </div>
      <div className="whitespace-pre-wrap py-5 leading-[1.75]">{d.content}</div>
      <div className="flex items-center gap-2 border-t border-line pt-4">
        <span className="rounded-xl bg-primary px-5 py-2 text-sm font-bold text-white">
          {tr.helpful}
        </span>
        <a
          href="/"
          className="rounded-xl border border-line px-5 py-2 text-sm text-muted hover:border-primary hover:text-primary"
        >
          {tr.to_list}
        </a>
      </div>

      {/* 답변(댓글) (D-120) — Q&A 포럼: comments = 답변 */}
      <section className="mt-6 border-t border-line pt-4">
        <h2 className="mb-3 text-sm font-extrabold text-ink">
          {tr.answers} <span className="text-muted">{comments.length}</span>
        </h2>
        {comments.length === 0 ? (
          <p className="text-sm text-muted">{tr.no_answers}</p>
        ) : (
          <ul className="flex flex-col gap-3">
            {comments.map((c) => (
              <li key={c.id} className="rounded-xl border border-line p-3.5">
                <div className="mb-1.5 flex items-center gap-2 text-[11px] text-muted">
                  <span className="flex h-5 w-5 items-center justify-center rounded-full bg-primary-soft text-[10px] font-extrabold text-primary-dark">
                    {(c.author ?? "G").slice(0, 1)}
                  </span>
                  <span className="font-semibold text-ink/80">{c.author ?? "Guest"}</span>
                  <span>·</span>
                  <span>{new Date(c.created_at).toLocaleDateString(lang)}</span>
                </div>
                <p className="whitespace-pre-wrap text-sm leading-6 text-ink/90">{c.content}</p>
              </li>
            ))}
          </ul>
        )}
      </section>
    </Card>
  );
}
