import { cookies } from "next/headers";
import type { Metadata } from "next";
import { Badge, Card } from "@ondol/front-ui";
import { excerpt, pickLang } from "@ondol/front-lib";
import { getPost } from "@/lib/api";
import { t } from "@/lib/i18n";

export const revalidate = 60;

// 동적 SEO 메타 (D-125) — 검색결과·SNS 공유가 글별 제목/요약을 갖는다.
// fetch가 ISR 캐시로 중복 제거되므로 본문 렌더와 이중 호출 비용은 없다.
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
        {tr("err_load")}
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  return (
    <Card className="mx-auto max-w-3xl rounded-xl p-6">
      <div className="mb-1.5 flex items-center gap-2">
        <Badge variant="soft">{tr("detail_board")}</Badge>
      </div>
      <h1 className="text-xl font-extrabold tracking-tight">{d.title}</h1>
      <div className="mt-1.5 flex items-center gap-2 border-b border-line pb-4 text-xs text-muted">
        {/* 작성자 → 프로필 (D-132) */}
        <a href={`/u/${encodeURIComponent(d.author)}`} className="font-semibold text-ink/80 hover:text-primary hover:underline">
          {d.author}
        </a>
        <span>·</span>
        <span>{new Date(d.created_at).toLocaleDateString(lang)}</span>
        <span>·</span>
        <span>
          {tr("hits")} {d.hit.toLocaleString()}
        </span>
      </div>
      <div className="whitespace-pre-wrap py-5 leading-7">{d.content}</div>
      <div className="flex justify-center gap-2 border-t border-line pt-4">
        <span className="rounded-xl bg-primary px-5 py-2 text-sm font-bold text-white">
          {tr("like")}
        </span>
        <a
          href="/"
          className="rounded-xl border border-line px-5 py-2 text-sm text-muted hover:border-primary hover:text-primary"
        >
          {tr("to_list")}
        </a>
      </div>

      {/* 댓글 (D-120) — 코어 /api/v1/posts/{id} 응답의 comments 를 렌더 */}
      <section className="mt-6 border-t border-line pt-4">
        <h2 className="mb-3 text-sm font-extrabold text-ink">
          {tr("comments")} <span className="text-muted">{comments.length}</span>
        </h2>
        {comments.length === 0 ? (
          <p className="text-sm text-muted">{tr("no_comments")}</p>
        ) : (
          <ul className="flex flex-col gap-2.5">
            {comments.map((c) => (
              <li key={c.id} className="rounded-lg border border-line px-3 py-2.5">
                <div className="mb-1 flex items-center gap-2 text-[11px] text-muted">
                  <span className="font-semibold text-ink/80">{c.author ?? "Guest"}</span>
                  <span>·</span>
                  <span>{new Date(c.created_at).toLocaleDateString(lang)}</span>
                </div>
                <p className="whitespace-pre-wrap text-[13px] leading-6 text-ink/90">{c.content}</p>
              </li>
            ))}
          </ul>
        )}
      </section>
    </Card>
  );
}
