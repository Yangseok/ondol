// rBoard 헤드리스 API 클라이언트 (D-066 P3)
const BASE = process.env.RBOARD_API_URL ?? "http://127.0.0.1:3000";

// ISR: 60초마다 정적 재생성 + 웹훅 온디맨드 재검증(app/api/revalidate)
const ISR = { next: { revalidate: 60, tags: ["rboard"] } } as const;

export interface MenuNode { id: number; title: string; url: string; children: MenuNode[] }
export interface SiteData {
  site: { name: string; description: string; footer: string; url: string };
  render_mode: "classic" | "headless";
  theme: string;
  tokens: Record<string, string>;
  menus: MenuNode[];
}

async function get<T>(path: string): Promise<T> {
  const res = await fetch(`${BASE}${path}`, ISR);
  if (!res.ok) throw new Error(`rBoard ${path} → ${res.status}`);
  return res.json() as Promise<T>;
}

/** 사이트 메타 + 네비 + 디자인 토큰 + 렌더 모드 (공개·토큰 불필요) */
export const getSite = () => get<SiteData>("/api/site");

/** 디자인 토큰(c-primary 등) → CSS 변수 문자열 (:root에 주입) */
export function tokensToCss(tokens: Record<string, string>): string {
  return Object.entries(tokens)
    .map(([k, v]) => `--${k}: ${v};`)
    .join(" ");
}

// 콘텐츠 읽기는 /api/v1/* (D-057). 공개 읽기 정책에 따라 토큰이 필요할 수 있다.
export const getBoards = () => get<unknown>("/api/v1/boards");
export const getPosts = (slug: string) => get<unknown>(`/api/v1/boards/${slug}/posts`);
