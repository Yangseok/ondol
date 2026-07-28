// Ondol 헤드리스 프런트 공유 라이브러리 (트랙 B, D-111).
// 유형별 프런트가 동일하게 쓰는 API 클라이언트/타입/토큰 유틸을 한곳에 모은다
// (community·forum 에서 중복되던 lib/api.ts 를 추출). 결정 C: client_credentials 토큰.

// ── 다국어 (D-111 §6 i18n 실배선) ──────────────────────────────
// 트랙 B는 쿠키(lang) 기반. 각 앱의 /lang/{code} 라우트가 쿠키를 굽고,
// 서버 컴포넌트가 cookies()로 읽어 앱별 사전(t)으로 렌더한다.
export type Lang = "ko" | "en" | "ja";
export const LANGS: readonly Lang[] = ["ko", "en", "ja"] as const;

/**
 * 앱별 사전 → 언어별 조회 함수 (D-166).
 *
 * 10벌이 각자 `export const t = (lang) => dict[lang]` 를 적고 있었는데 **community 만
 * 커링**(`(lang) => (k) => dict[lang][k]`)이라 호출 형태가 달랐다. 같은 이름의 함수가
 * 앱마다 다르게 동작하면, 앱을 옮겨 다니며 코드를 읽을 때 매번 시그니처를 확인해야 한다.
 * 여기 한 벌로 수렴시키고 각 앱은 사전만 넘긴다.
 *
 * 반환 타입은 사전에서 **그대로 추론**되므로 키 오타는 컴파일 타임에 잡힌다.
 * 값 타입을 `string` 으로 좁히지 않는 이유: 일부 사전은 보간 함수를 값으로 갖는다
 * (`stats: (n, s) => string`). 좁히면 그런 앱이 컴파일되지 않는다.
 */
export function createDict<D extends Record<Lang, object>>(dict: D): (lang: Lang) => D[Lang] {
  return (lang: Lang) => dict[lang];
}

/** 쿠키 값 → 유효 언어 (기본 ko — 국내향 데모, D-093 정책과 동일) */
export function pickLang(v?: string | null): Lang {
  return v === "en" || v === "ja" ? v : "ko";
}

/** /lang/{code} 라우트 응답 — 쿠키 설정 + 이전 페이지로 복귀 (next 의존 없는 순수 Web API) */
export function langRedirect(req: Request, code: string): Response {
  const lang = pickLang(code);
  const back = req.headers.get("referer") ?? new URL(req.url).origin + "/";
  return new Response(null, {
    status: 303,
    headers: {
      Location: back,
      "Set-Cookie": `lang=${lang}; Path=/; Max-Age=31536000; SameSite=Lax`,
    },
  });
}

export interface MenuNode {
  id: number;
  title: string;
  url: string;
  children: MenuNode[];
}
export interface SiteData {
  site: { name: string; description: string; footer: string; url: string };
  render_mode: "classic" | "headless";
  theme: string;
  tokens: Record<string, string>;
  menus: MenuNode[];
}
export interface PostRow {
  id: number;
  title: string;
  author: string;
  comment_count: number;
  created_at: string;
  // 목록 확장 필드 (D-112 후속) — 상세 N+1 없이 목록 렌더
  category: string;
  likes: number;
  hit: number;
  summary: string;
  /** 표지 사진 (D-116) — '/'로 시작하면 백엔드 정적 자산, 그 외는 업로드 파일명 */
  cover_image: string;
}
export interface PostList {
  data: PostRow[];
  page: { page: number; per_page: number; total: number };
}
export interface PostDetail {
  data: {
    id: number;
    title: string;
    content: string;
    author: string;
    created_at: string;
    hit: number;
    board_slug: string;
  };
  comments: { id: number; author?: string; content: string; created_at: string }[];
}

export interface ClientConfig {
  /** 백엔드 베이스 URL. 기본값 env CMS_BASE_URL */
  base?: string;
  /** 고정 데모 OAuth 클라이언트 id/secret. 기본값 env CMS_CLIENT_ID/SECRET */
  clientId?: string;
  clientSecret?: string;
  /** ISR 재검증 태그(유형별로 분리) */
  tag?: string;
  /** 요청 스코프 (기본 board:read) */
  scope?: string;
  /** ISR 재검증 주기(초, 기본 60) */
  revalidate?: number;
}

export interface WikiRow {
  title: string;
  updated_at: string;
}
export interface WikiList {
  data: WikiRow[];
  page: { page: number; per_page: number };
}
export interface WikiPage {
  data: { title: string; content: string; updated_at: string };
}

// 통합검색 (D-126) — 코어 GET /api/v1/search (search:read). 게시글 + 위키를 함께 돌려준다.
export interface SearchHit {
  id: number;
  title: string;
  board_slug: string;
}
export interface SearchResult {
  data: {
    posts: SearchHit[];
    wiki: { title: string }[];
  };
}

export interface ProductRow {
  id: number;
  name: string;
  price: number;
  stock: number;
  summary: string;
  image: string;
  category_id: number | null;
}
export interface ProductList {
  data: ProductRow[];
  page: { page: number; per_page: number; total: number };
}
export interface ProductDetail {
  data: {
    id: number;
    name: string;
    price: number;
    stock: number;
    summary: string;
    content: string;
    image: string;
  };
  // 구매 후기 (D-121) — 별점 요약 + 목록
  rating: number | null;
  review_count: number;
  reviews: { id: number; author: string; rating: number; content: string; created_at: string }[];
}

// 예약·예매 (D-112/D-113)
export interface ReserveEvent {
  id: number;
  title: string;
  venue: string;
  starts_at: string | null;
  price: number;
  capacity: number | null;
  /** 'event'(공연/정원형) | 'stay'(기간형 숙박 — 가격은 1박 기준, D-113) */
  kind: string;
  state: string; // open | upcoming | soldout | closed
  remaining: number;
  total: number;
}
export interface StayDay {
  day: string; // YYYY-MM-DD
  dnum: number;
  booked: number;
}
export interface StayDays {
  data: StayDay[];
  capacity: number | null;
  kind: string;
}
export interface EventList {
  data: ReserveEvent[];
}
export interface SeatRow {
  seat_no: string;
  booked: boolean;
  /** 등급별 가격 (D-118) — 등급가 없으면 회차 기본가 */
  price: number;
}
export interface SeatList {
  data: SeatRow[];
  /** 등급 → 가격 맵 (D-118, 빈 객체 = 단일가) */
  grades: Record<string, number>;
  base_price: number;
}

// 책 리더 (D-112)
export interface BookRow {
  id: number;
  title: string;
  genre: string;
  logline: string;
  readable: number;
  total: number;
}
export interface BookList {
  data: BookRow[];
}
export interface BookNodeRow {
  id: number;
  kind: string; // part | chapter | section
  title: string;
  depth: number;
  has_content: boolean;
}
export interface BookDetail {
  data: { id: number; title: string; genre: string; logline: string };
  nodes: BookNodeRow[];
}
export interface BookNodeContent {
  data: { id: number; title: string; kind: string; content: string };
}

export interface OndolClient {
  getSite(): Promise<SiteData>;
  getPosts(slug: string, cat?: string, page?: number): Promise<PostList>;
  getPost(id: string | number): Promise<PostDetail>;
  getWikiPages(q?: string, page?: number): Promise<WikiList>;
  getWikiPage(title: string): Promise<WikiPage>;
  /** 통합검색 (D-126, search:read) — 빈 질의는 빈 결과 */
  search(q: string): Promise<SearchResult>;
  getProducts(q?: string, page?: number): Promise<ProductList>;
  getProduct(id: string | number): Promise<ProductDetail>;
  getEvents(params?: { q?: string; date?: string; guests?: number }): Promise<EventList>;
  getSeats(id: string | number): Promise<SeatList>;
  getDays(id: string | number, from?: string, to?: string): Promise<StayDays>;
  getBooks(): Promise<BookList>;
  getBook(id: string | number): Promise<BookDetail>;
  getBookNode(id: string | number, node: string | number): Promise<BookNodeContent>;
  /** 이미지 경로 → 절대 URL (D-116): '/'·http 는 백엔드/원본 그대로, 그 외 /uploads/ 파일 */
  assetUrl(path: string): string;
}

/** 유형별 프런트에서 1개 생성해 쓰는 헤드리스 클라이언트. */
export function createOndolClient(cfg: ClientConfig = {}): OndolClient {
  const base = cfg.base ?? process.env.CMS_BASE_URL ?? "http://127.0.0.1:3000";
  const clientId = cfg.clientId ?? process.env.CMS_CLIENT_ID ?? "";
  const clientSecret = cfg.clientSecret ?? process.env.CMS_CLIENT_SECRET ?? "";
  const scope = cfg.scope ?? "board:read";
  const ISR = { next: { revalidate: cfg.revalidate ?? 60, tags: [cfg.tag ?? "ondol"] } };

  let cached: { token: string; exp: number } | null = null;

  async function token(): Promise<string> {
    if (cached && cached.exp > Date.now() + 5000) return cached.token;
    const body = new URLSearchParams({
      grant_type: "client_credentials",
      client_id: clientId,
      client_secret: clientSecret,
      scope,
    });
    // Next의 patched fetch가 URLSearchParams 본문의 content-type을 놓치는 경우가 있어
    // 명시적으로 폼 인코딩 헤더 + 문자열 본문으로 보낸다(백엔드 Form 추출기 호환).
    const res = await fetch(`${base}/api/oauth/token`, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: body.toString(),
      cache: "no-store",
    });
    if (!res.ok) throw new Error(`Ondol token → ${res.status}`);
    const j = (await res.json()) as { access_token: string; expires_in?: number };
    cached = { token: j.access_token, exp: Date.now() + (j.expires_in ?? 3600) * 1000 };
    return cached.token;
  }

  async function authed<T>(path: string): Promise<T> {
    const t = await token();
    const res = await fetch(`${base}${path}`, { ...ISR, headers: { Authorization: `Bearer ${t}` } });
    if (!res.ok) throw new Error(`Ondol ${path} → ${res.status}`);
    return res.json() as Promise<T>;
  }

  return {
    async getSite() {
      const res = await fetch(`${base}/api/site`, ISR);
      if (!res.ok) throw new Error(`Ondol /api/site → ${res.status}`);
      return res.json() as Promise<SiteData>;
    },
    getPosts: (slug, cat = "", page = 1) => {
      const qs = new URLSearchParams();
      if (cat) qs.set("cat", cat);
      if (page > 1) qs.set("page", String(page));
      const q = qs.toString();
      return authed<PostList>(`/api/v1/boards/${slug}/posts${q ? `?${q}` : ""}`);
    },
    getPost: (id) => authed<PostDetail>(`/api/v1/posts/${id}`),
    getWikiPages: (q = "", page = 1) => {
      const qs = new URLSearchParams();
      if (q) qs.set("q", q);
      if (page > 1) qs.set("page", String(page));
      const s = qs.toString();
      return authed<WikiList>(`/api/v1/wiki/pages${s ? `?${s}` : ""}`);
    },
    getWikiPage: (title) => authed<WikiPage>(`/api/v1/wiki/pages/${encodeURIComponent(title)}`),
    search: (q) => {
      if (!q.trim()) return Promise.resolve({ data: { posts: [], wiki: [] } });
      return authed<SearchResult>(`/api/v1/search?q=${encodeURIComponent(q.trim())}`);
    },
    getProducts: (q = "", page = 1) => {
      const qs = new URLSearchParams();
      if (q) qs.set("q", q);
      if (page > 1) qs.set("page", String(page));
      const s = qs.toString();
      return authed<ProductList>(`/api/v1/shop/products${s ? `?${s}` : ""}`);
    },
    getProduct: (id) => authed<ProductDetail>(`/api/v1/shop/products/${id}`),
    getEvents: (params = {}) => {
      const qs = new URLSearchParams();
      if (params.q) qs.set("q", params.q);
      if (params.date) qs.set("date", params.date);
      if (params.guests && params.guests > 1) qs.set("guests", String(params.guests));
      const q = qs.toString();
      return authed<EventList>(`/api/v1/reserve/events${q ? `?${q}` : ""}`);
    },
    getSeats: (id) => authed<SeatList>(`/api/v1/reserve/events/${id}/seats`),
    getDays: (id, from, to) => {
      const qs = new URLSearchParams();
      if (from) qs.set("from", from);
      if (to) qs.set("to", to);
      const q = qs.toString();
      return authed<StayDays>(`/api/v1/reserve/events/${id}/days${q ? `?${q}` : ""}`);
    },
    getBooks: () => authed<BookList>(`/api/v1/books`),
    getBook: (id) => authed<BookDetail>(`/api/v1/books/${id}`),
    getBookNode: (id, node) => authed<BookNodeContent>(`/api/v1/books/${id}/nodes/${node}`),
    assetUrl: (path) =>
      path.startsWith("http://") || path.startsWith("https://")
        ? path
        : path.startsWith("/")
          ? `${base}${path}`
          : `${base}/uploads/${path}`,
  };
}

/** HTML/공백을 걷어낸 발췌 — 상세 페이지 `generateMetadata`의 description 용 (D-125).
 *  코어 API가 주는 content(HTML)나 긴 본문을 검색결과·SNS 카드 길이로 줄인다. */
export function excerpt(html: string, max = 160): string {
  const text = html
    .replace(/<[^>]*>/g, " ")
    .replace(/&nbsp;/g, " ")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/\s+/g, " ")
    .trim();
  return text.length > max ? `${text.slice(0, max - 1).trimEnd()}…` : text;
}

/** 페이지 수 계산 — Pager와 목록 페이지가 공유 (D-125) */
export function totalPages(page: { per_page: number; total: number }): number {
  return Math.max(1, Math.ceil(page.total / Math.max(1, page.per_page)));
}

/** 디자인 토큰(c-primary 등) → :root 주입용 CSS 변수 문자열 */
export function tokensToCss(tokens: Record<string, string>): string {
  return Object.entries(tokens)
    .map(([k, v]) => `--${k}: ${v};`)
    .join(" ");
}

// ── 구조화 데이터 (JSON-LD, D-166) ───────────────────────────────
//
// 트랙 B 10벌에 JSON-LD 가 **0건**이었다. `generateMetadata` 로 OG/description 은 채웠지만,
// 검색엔진이 상품·매물·채용을 **구조화된 개체로 이해하는 경로**는 비어 있었다 —
// 서버 렌더(트랙 A)는 D-041 에서 이미 넣었으므로 두 트랙의 SEO 수준이 갈려 있었다.
//
// 문자열을 그대로 `<script>` 에 넣으면 `</script>` 를 포함한 데이터가 문서를 깨뜨릴 수 있어
// `<` 를 이스케이프한다(XSS 가 아니라 파싱 깨짐 방지 — 값은 우리 API 에서 온다).

/** JSON-LD 한 덩어리를 안전하게 직렬화한다. */
export function jsonLd(data: unknown): string {
  return JSON.stringify(data).replace(/</g, "\\u003c");
}

/** 상품 구조화 데이터 (schema.org/Product) */
export function productJsonLd(p: {
  name: string;
  description?: string;
  image?: string;
  price: number;
  currency?: string;
  inStock?: boolean;
  rating?: number | null;
  reviewCount?: number;
}) {
  return {
    "@context": "https://schema.org",
    "@type": "Product",
    name: p.name,
    ...(p.description ? { description: p.description } : {}),
    ...(p.image ? { image: p.image } : {}),
    offers: {
      "@type": "Offer",
      price: p.price,
      priceCurrency: p.currency ?? "KRW",
      availability: `https://schema.org/${p.inStock === false ? "OutOfStock" : "InStock"}`,
    },
    ...(p.rating && p.reviewCount
      ? {
          aggregateRating: {
            "@type": "AggregateRating",
            ratingValue: p.rating,
            reviewCount: p.reviewCount,
          },
        }
      : {}),
  };
}

/** 채용 공고 구조화 데이터 (schema.org/JobPosting) */
export function jobPostingJsonLd(j: {
  title: string;
  description?: string;
  datePosted?: string;
  employmentType?: string;
  organization?: string;
  location?: string;
}) {
  return {
    "@context": "https://schema.org",
    "@type": "JobPosting",
    title: j.title,
    ...(j.description ? { description: j.description } : {}),
    ...(j.datePosted ? { datePosted: j.datePosted } : {}),
    ...(j.employmentType ? { employmentType: j.employmentType } : {}),
    hiringOrganization: { "@type": "Organization", name: j.organization ?? "Ondol" },
    ...(j.location
      ? { jobLocation: { "@type": "Place", address: { "@type": "PostalAddress", addressLocality: j.location } } }
      : {}),
  };
}

/** 매물 구조화 데이터 (schema.org/Residence + Offer) */
export function listingJsonLd(l: {
  name: string;
  description?: string;
  image?: string;
  price?: number;
  currency?: string;
  address?: string;
  floorSize?: number;
}) {
  return {
    "@context": "https://schema.org",
    "@type": "Residence",
    name: l.name,
    ...(l.description ? { description: l.description } : {}),
    ...(l.image ? { image: l.image } : {}),
    ...(l.address
      ? { address: { "@type": "PostalAddress", addressLocality: l.address } }
      : {}),
    ...(l.floorSize
      ? { floorSize: { "@type": "QuantitativeValue", value: l.floorSize, unitCode: "MTK" } }
      : {}),
    ...(l.price
      ? { offers: { "@type": "Offer", price: l.price, priceCurrency: l.currency ?? "KRW" } }
      : {}),
  };
}
