import { Badge, Card } from "@ondol/front-ui";
import { getPost } from "@/lib/api";

export const revalidate = 60;

export default async function PostPage({ params }: { params: { id: string } }) {
  let d;
  try {
    d = (await getPost(params.id)).data;
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        글을 불러오지 못했습니다.
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  return (
    <Card className="mx-auto max-w-3xl rounded-xl p-6">
      <div className="mb-1.5 flex items-center gap-2">
        <Badge variant="soft">디자인 갤러리</Badge>
      </div>
      <h1 className="text-xl font-extrabold tracking-tight">{d.title}</h1>
      <div className="mt-1.5 flex items-center gap-2 border-b border-line pb-4 text-xs text-muted">
        <span className="font-semibold text-ink/80">{d.author}</span>
        <span>·</span>
        <span>{new Date(d.created_at).toLocaleDateString("ko-KR")}</span>
        <span>·</span>
        <span>조회 {d.hit.toLocaleString("ko-KR")}</span>
      </div>
      <div className="whitespace-pre-wrap py-5 leading-7">{d.content}</div>
      <div className="flex justify-center gap-2 border-t border-line pt-4">
        <span className="rounded-xl bg-primary px-5 py-2 text-sm font-bold text-white">
          👍 추천
        </span>
        <a
          href="/"
          className="rounded-xl border border-line px-5 py-2 text-sm text-muted hover:border-primary hover:text-primary"
        >
          목록으로
        </a>
      </div>
    </Card>
  );
}
