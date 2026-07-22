// jobs 프런트의 얇은 어댑터 — 공유 라이브러리(@ondol/front-lib)로 위임 (D-111).
import { createOndolClient, tokensToCss as _tokensToCss } from "@ondol/front-lib";

const cms = createOndolClient({
  tag: "jobs",
  base: process.env.CMS_BASE_URL || "http://127.0.0.1:3007",
  clientId: "jobs-headless",
  clientSecret: "jobs-headless-demo-secret",
});

export const getSite = () => cms.getSite();
export const getPosts = (slug: string, cat = "", page = 1) => cms.getPosts(slug, cat, page);
export const getPost = (id: string | number) => cms.getPost(id);
export const tokensToCss = _tokensToCss;

// 구조화 공고 검색 (D-128) — 사이트 전용 /jobs/search.json(직무·지역·경력 필터).
// 코어 헤드리스 목록 API(cat만 지원)를 넘어서는 고급 필터의 소스(re/geo.json 패턴).
export interface JobRow {
  id: number;
  title: string;
  category: string;
  company: string;
  location: string;
  region: string;
  career: string;
  salary: string;
}
export async function getJobs(
  cat = "",
  region = "",
  career = "",
): Promise<JobRow[]> {
  const base = process.env.CMS_BASE_URL || "http://127.0.0.1:3007";
  const qs = new URLSearchParams();
  if (cat) qs.set("cat", cat);
  if (region) qs.set("region", region);
  if (career) qs.set("career", career);
  const q = qs.toString();
  const res = await fetch(`${base}/jobs/search.json${q ? `?${q}` : ""}`, {
    next: { revalidate: 60, tags: ["jobs"] },
  });
  if (!res.ok) throw new Error(`Ondol /jobs/search.json → ${res.status}`);
  return res.json() as Promise<JobRow[]>;
}

// 트랙 B는 읽기 전용(D-112) — 지원(쓰기)은 같은 백엔드의 트랙 A 서버 flow(/jobs/{id})로
// 핸드오프한다(reserve 의 bookingUrl 패턴, D-120). BOOKING_URL 처럼 별도 지정도 가능.
export const siteUrl = () => process.env.CMS_BASE_URL || "http://127.0.0.1:3007";

export type { SiteData, PostRow, PostList, PostDetail, MenuNode } from "@ondol/front-lib";
