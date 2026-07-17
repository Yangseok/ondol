import { getPost } from "@/lib/api";

export const revalidate = 60;

export default async function PostPage({ params }: { params: { id: string } }) {
  let d;
  try {
    d = (await getPost(params.id)).data;
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        기사를 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <article className="mx-auto max-w-2xl py-8">
      <span className="font-mono text-[11px] font-extrabold uppercase tracking-[.14em] text-primary">
        피처
      </span>
      <h1 className="mt-2 font-serif text-[32px] font-bold leading-[1.18] tracking-tight">
        {d.title}
      </h1>
      <div className="mt-3 flex items-center gap-2 text-[13px] text-muted">
        <span className="font-semibold text-ink/70">{d.author}</span>
        <span>·</span>
        <span>{new Date(d.created_at).toLocaleDateString("ko-KR")}</span>
        <span>·</span>
        <span>조회 {d.hit.toLocaleString("ko-KR")}</span>
      </div>
      <div className="my-6 h-[3px] w-14 bg-ink" />
      <div className="whitespace-pre-wrap font-serif text-[18px] leading-[1.9] text-ink/90">
        {d.content}
      </div>
      <div className="mt-10 border-t border-line pt-5">
        <a href="/" className="text-sm font-semibold text-primary hover:text-primary-dark">
          ← 목록으로
        </a>
      </div>
    </article>
  );
}
