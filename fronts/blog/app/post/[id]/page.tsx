import { getPost } from "@/lib/api";

export const revalidate = 60;

export default async function PostPage({ params }: { params: { id: string } }) {
  let d;
  try {
    d = (await getPost(params.id)).data;
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        글을 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  return (
    <article className="py-8">
      <h1 className="font-serif text-[30px] font-bold leading-tight tracking-tight">{d.title}</h1>
      <div className="mt-3 flex items-center gap-2 text-[13px] text-muted">
        <span className="font-semibold text-ink/70">{d.author}</span>
        <span>·</span>
        <span>{new Date(d.created_at).toLocaleDateString("ko-KR")}</span>
        <span>·</span>
        <span>조회 {d.hit.toLocaleString("ko-KR")}</span>
      </div>
      <div className="mx-0 my-7 h-px bg-line" />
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
