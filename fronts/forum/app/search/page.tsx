import { cookies } from "next/headers";
import type { Metadata } from "next";
import { SearchForm, SearchResults } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";
import { search } from "@/lib/api";

// 통합검색 (D-126) — 코어 /api/v1/search(search:read). 게시글 결과만 렌더.
export const metadata: Metadata = { title: "검색", robots: { index: false } };

export default async function SearchPage({ searchParams }: { searchParams: { q?: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const q = (searchParams.q ?? "").trim();
  let posts: { id: number; title: string; board_slug: string }[] = [];
  try {
    if (q) posts = (await search(q)).data.posts;
  } catch {
    // 검색 실패는 빈 결과로 — 폼은 계속 노출
  }
  return (
    <section className="mx-auto max-w-2xl py-4">
      <SearchForm lang={lang} defaultValue={q} className="mb-6" />
      <SearchResults lang={lang} q={q} posts={posts} wiki={[]} />
    </section>
  );
}
