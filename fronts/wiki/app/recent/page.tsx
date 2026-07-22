import { getWikiPages } from "@/lib/api";
import { cookies } from "next/headers";
import type { Metadata } from "next";
import { pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;
export const metadata: Metadata = { title: "최근 변경" };

// 최근 변경 (D-130) — 위키 문서를 최종 수정 최신순으로(코어 목록 API가 updated_at DESC 정렬).
export default async function RecentPage() {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let pages: { title: string; updated_at: string }[] = [];
  try {
    pages = (await getWikiPages()).data;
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
    <article>
      <h1 className="text-[24px] font-extrabold tracking-tight">{tr.recent}</h1>
      <ul className="mt-5 divide-y divide-line">
        {pages.map((p) => (
          <li key={p.title} className="flex items-center justify-between py-2.5">
            <a
              href={`/doc/${encodeURIComponent(p.title)}`}
              className="text-[15px] font-semibold text-ink/85 hover:text-primary"
            >
              {p.title}
            </a>
            <time className="text-xs text-muted [font-variant-numeric:tabular-nums]">
              {new Date(p.updated_at).toLocaleDateString(lang)}
            </time>
          </li>
        ))}
      </ul>
    </article>
  );
}
