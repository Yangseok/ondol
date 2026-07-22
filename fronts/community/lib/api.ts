// community 프런트의 얇은 어댑터 — 공유 라이브러리(@ondol/front-lib)로 위임 (D-111).
// base/자격 기본값을 여기서 주입해 env 없이도 동작(고정 데모 클라이언트).
import { createOndolClient, tokensToCss as _tokensToCss } from "@ondol/front-lib";

const cms = createOndolClient({
  tag: "community",
  scope: "board:read search:read",
  base: process.env.CMS_BASE_URL ?? "http://127.0.0.1:3001",
  clientId: process.env.CMS_CLIENT_ID ?? "community-headless",
  clientSecret: process.env.CMS_CLIENT_SECRET ?? "community-headless-demo-secret",
});

export const getSite = () => cms.getSite();
export const getPosts = (slug: string, cat = "", page = 1) => cms.getPosts(slug, cat, page);
export const getPost = (id: string | number) => cms.getPost(id);
export const search = (q: string) => cms.search(q);
export const tokensToCss = _tokensToCss;

// 회원 프로필 (D-132) — 사이트 전용 /profile.json?nick=<닉네임>(작성자별 글 목록).
// 트랙 B는 읽기 전용이라 닉네임이 유일한 작성자 식별자(geo.json 패턴).
export interface Profile {
  found: boolean;
  nickname: string;
  joined_at?: string;
  post_count?: number;
  posts?: { id: number; title: string; board_slug: string; category: string; created_at: string; likes: number }[];
}
export async function getProfile(nick: string): Promise<Profile> {
  const base = process.env.CMS_BASE_URL ?? "http://127.0.0.1:3001";
  const res = await fetch(`${base}/profile.json?nick=${encodeURIComponent(nick)}`, {
    next: { revalidate: 60, tags: ["community"] },
  });
  if (!res.ok) throw new Error(`Ondol /profile.json → ${res.status}`);
  return res.json() as Promise<Profile>;
}

export type { SiteData, PostRow, PostList, PostDetail, MenuNode, SearchResult } from "@ondol/front-lib";
