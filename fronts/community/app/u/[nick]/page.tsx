import { cookies } from "next/headers";
import type { Metadata } from "next";
import { Badge, Card } from "@ondol/front-ui";
import { pickLang } from "@ondol/front-lib";
import { getProfile } from "@/lib/api";
import { t } from "@/lib/i18n";

export const revalidate = 60;

export async function generateMetadata({ params }: { params: { nick: string } }): Promise<Metadata> {
  return { title: decodeURIComponent(params.nick), robots: { index: false } };
}

// 회원 프로필 (D-132) — 닉네임으로 그 회원이 쓴 글을 모아 보여준다.
export default async function ProfilePage({ params }: { params: { nick: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  const nick = decodeURIComponent(params.nick);
  let profile;
  try {
    profile = await getProfile(nick);
  } catch (e) {
    return (
      <Card className="p-6 text-muted">
        {tr("err_load")}
        <br />
        <small>{String(e)}</small>
      </Card>
    );
  }
  if (!profile.found) {
    return <Card className="p-8 text-center text-muted">{tr("profile_notfound")}</Card>;
  }
  const posts = profile.posts ?? [];
  return (
    <section className="mx-auto max-w-2xl">
      <header className="flex items-center gap-4 border-b border-line pb-5">
        <span className="flex h-14 w-14 flex-none items-center justify-center rounded-full bg-primary-soft text-xl font-extrabold text-primary-dark">
          {nick.slice(0, 1)}
        </span>
        <div>
          <h1 className="text-[20px] font-extrabold tracking-tight">{nick}</h1>
          <div className="mt-0.5 text-xs text-muted">
            {tr("profile_posts")} {profile.post_count}
            {profile.joined_at && (
              <>
                {" · "}
                {tr("profile_joined")} {new Date(profile.joined_at).toLocaleDateString(lang)}
              </>
            )}
          </div>
        </div>
      </header>
      <h2 className="mt-5 mb-2 text-xs font-extrabold uppercase tracking-widest text-muted">
        {tr("profile_posts")} <span className="text-primary">{posts.length}</span>
      </h2>
      {posts.length === 0 ? (
        <p className="py-8 text-center text-sm text-muted">{tr("profile_none")}</p>
      ) : (
        <ul className="flex flex-col gap-1.5">
          {posts.map((p) => (
            <li key={p.id}>
              <a
                href={`/post/${p.id}`}
                className="flex items-center gap-2 rounded-lg border border-line px-3.5 py-2.5 text-[14px] hover:border-primary hover:text-primary"
              >
                {p.category && (
                  <Badge variant="soft" className="flex-none px-1.5 text-[11px]">
                    {p.category}
                  </Badge>
                )}
                <span className="min-w-0 flex-1 truncate">{p.title}</span>
                <span className="flex-none text-xs text-muted">
                  {new Date(p.created_at).toLocaleDateString(lang)}
                </span>
              </a>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
