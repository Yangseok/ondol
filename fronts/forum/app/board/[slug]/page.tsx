import { cookies } from "next/headers";
import { notFound } from "next/navigation";
import { Card } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";
import { getPosts } from "@/lib/api";
import { t } from "@/lib/i18n";
import BoardTabs from "@/app/BoardTabs";
import ThreadList from "@/app/ThreadList";

export const revalidate = 60;

// 포럼은 게시판 2개를 시드한다(ask/dev). 홈은 ask, 이 라우트가 나머지를 연다 (D-120).
const BOARDS = ["ask", "dev"] as const;

export default async function BoardPage({ params }: { params: { slug: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  if (!BOARDS.includes(params.slug as (typeof BOARDS)[number])) notFound();
  let rows;
  try {
    rows = (await getPosts(params.slug)).data;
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
    <section>
      <BoardTabs active={params.slug} lang={lang} />
      <ThreadList rows={rows} />
    </section>
  );
}
