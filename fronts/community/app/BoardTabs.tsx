import type { Lang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

// 갤러리(게시판) 스위처 (D-120) — 시드된 gd/talk 를 모두 도달 가능하게.
// gd 는 홈('/'), 나머지는 /board/{slug}. active 로 현재 게시판 강조.
const TABS = [
  { slug: "gd", href: "/", label: "board_gd" as const },
  { slug: "talk", href: "/board/talk", label: "board_talk" as const },
];

export default function BoardTabs({ active, lang }: { active: string; lang: Lang }) {
  const tr = t(lang);
  return (
    <nav className="flex items-center gap-1.5 text-[13px]">
      {TABS.map((b) => {
        const on = b.slug === active;
        return (
          <a
            key={b.slug}
            href={b.href}
            className={
              "rounded-lg px-3 py-1.5 font-bold transition " +
              (on
                ? "bg-primary text-white"
                : "text-muted hover:bg-primary-soft hover:text-primary-dark")
            }
          >
            {tr(b.label)}
          </a>
        );
      })}
    </nav>
  );
}
