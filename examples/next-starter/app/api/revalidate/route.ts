// 온디맨드 재검증 (D-066 P3) — rBoard 웹훅(D-057)이 글 발행 시 호출.
// 예: POST /api/revalidate?secret=...&tag=rboard
import { revalidateTag, revalidatePath } from "next/cache";
import { NextRequest, NextResponse } from "next/server";

export async function POST(req: NextRequest) {
  const { searchParams } = new URL(req.url);
  if (searchParams.get("secret") !== process.env.REVALIDATE_SECRET) {
    return NextResponse.json({ error: "invalid secret" }, { status: 401 });
  }
  const tag = searchParams.get("tag");
  const path = searchParams.get("path");
  if (tag) revalidateTag(tag);
  if (path) revalidatePath(path);
  return NextResponse.json({ revalidated: true, tag, path });
}
