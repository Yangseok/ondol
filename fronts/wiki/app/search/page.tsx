import { cookies } from "next/headers";
import type { Metadata } from "next";
import { SearchForm, SearchResults } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";
import { search } from "@/lib/api";

// 통합검색 (D-126) — 위키 문서 결과만 렌더(wikiHref 제공 → 위키 섹션 노출, 게시글 숨김).
export const metadata: Metadata = { title: "검색", robots: { index: false } };

export default async function SearchPage({ searchParams }: { searchParams: { q?: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const q = (searchParams.q ?? "").trim();
  let wiki: { title: string }[] = [];
  try {
    if (q) wiki = (await search(q)).data.wiki;
  } catch {
    // 검색 실패는 빈 결과로
  }
  return (
    <section className="mx-auto max-w-2xl py-4">
      <SearchForm lang={lang} defaultValue={q} className="mb-6" />
      <SearchResults
        lang={lang}
        q={q}
        posts={[]}
        wiki={wiki}
        wikiHref={(title) => `/doc/${encodeURIComponent(title)}`}
      />
    </section>
  );
}
