import { APIRequestContext, Browser, Page, expect, test } from '@playwright/test';

/**
 * 파생 포트폴리오 스위트 공용 헬퍼.
 * 포트 배치는 docs/DERIVED-CATALOG.md §4 와 scripts/portfolio-e2e.sh 가 원본이다.
 */
export const BE: Record<string, number> = {
  community: 3001, forum: 3002, blog: 3003, magazine: 3004, wiki: 3005,
  shop: 3006, jobs: 3007, realestate: 3008, reserve: 3009, studio: 3010,
};
export const FE: Record<string, number> = {
  community: 3101, forum: 3102, blog: 3103, magazine: 3104, wiki: 3105,
  shop: 3106, jobs: 3107, realestate: 3108, reserve: 3110, studio: 3111,
};

export const be = (id: keyof typeof BE) => `http://127.0.0.1:${BE[id]}`;
export const fe = (id: keyof typeof FE) => `http://127.0.0.1:${FE[id]}`;

/** 오케스트레이션 스크립트가 ADMIN_INITIAL_PASSWORD 로 고정한 관리자 자격. */
export const ADMIN = { user: 'admin', pw: process.env.ADMIN_PW ?? 'admin123' };

/** 트랙 A 사이트에 로그인된 새 컨텍스트를 연다 (사이트별 baseURL 격리). */
export async function loginContext(
  browser: Browser,
  baseURL: string,
  user = ADMIN.user,
  pw = ADMIN.pw,
): Promise<{ page: Page; close: () => Promise<void> }> {
  const ctx = await browser.newContext({ baseURL });
  const page = await ctx.newPage();
  page.on('dialog', (d) => d.accept());
  await page.goto('/login');
  await page.fill('input[name="username"]', user);
  await page.fill('input[name="password"]', pw);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button[type="submit"], input[type="submit"]').first().click(),
  ]);
  return { page, close: () => ctx.close() };
}

/** KST 기준 오늘 + n일을 YYYY-MM-DD 로 (D-113 today_kst 와 동일 규약: UTC+9 고정 오프셋). */
export function kstDate(plusDays = 0): string {
  const d = new Date(Date.now() + 9 * 3600_000 + plusDays * 86400_000);
  return d.toISOString().slice(0, 10);
}

/**
 * 신규 회원 가입 + 로그인된 컨텍스트 반환 — 쓰기 플로우를 런 간 멱등하게 만든다
 * (코어 e2e/helpers.ts 의 registerUser 를 사이트 baseURL 격리형으로 옮긴 것).
 */
export async function freshUserContext(
  browser: Browser,
  baseURL: string,
): Promise<{ page: Page; username: string; close: () => Promise<void> }> {
  const ctx = await browser.newContext({ baseURL });
  const page = await ctx.newPage();
  page.on('dialog', (d) => d.accept());
  const username = `e2e${Date.now().toString(36)}${Math.floor(Math.random() * 1e4)}`;
  await page.goto('/register');
  await page.fill('input[name="username"]', username);
  await page.fill('input[name="password"]', 'e2epass123!');
  await page.fill('input[name="password2"]', 'e2epass123!');
  await page.fill('input[name="nickname"]', username);
  if (await page.locator('input[name="email"]').count())
    await page.fill('input[name="email"]', `${username}@example.test`);
  // 산술 캡차("a + b = ?")가 있으면 푼다 (D-091 기본 프로바이더)
  const cap = page.locator('input[name="captcha"]');
  if (await cap.count()) {
    const q = await page.locator('label:has(input[name="captcha"]) strong').first().textContent();
    const m = q?.match(/(\d+)\s*([+\-])\s*(\d+)/);
    if (m) await cap.fill(String(m[2] === '+' ? +m[1] + +m[3] : +m[1] - +m[3]));
  }
  for (const name of ['agree_terms', 'agree_privacy']) {
    const c = page.locator(`input[name="${name}"]`);
    if (await c.count()) await c.check();
  }
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button[type="submit"], input[type="submit"]').first().click(),
  ]);
  return { page, username, close: () => ctx.close() };
}

/** 데모 OAuth 클라이언트(D-111/D-112)로 액세스 토큰 발급 — 트랙 B의 계약 검증용. */
export async function apiToken(
  request: APIRequestContext,
  base: string,
  id: string,
  scope: string,
): Promise<string> {
  const res = await request.post(`${base}/api/oauth/token`, {
    form: {
      grant_type: 'client_credentials',
      client_id: `${id}-headless`,
      client_secret: `${id}-headless-demo-secret`,
      scope,
    },
  });
  expect(res.ok(), `토큰 발급 실패: ${res.status()}`).toBeTruthy();
  return (await res.json()).access_token as string;
}

/**
 * 트랙 B 공통 — 언어 전환(D-111 §6 i18n) 계약:
 * /lang/en 은 303 + Set-Cookie(lang=en), 쿠키가 있으면 <html lang> 이 바뀐다.
 */
export function langSwitchTest(feBase: string) {
  test('트랙 B — 언어 전환: /lang/en → 303 + 쿠키 + <html lang="en">', async ({ page, request }) => {
    const res = await request.get(`${feBase}/lang/en`, { maxRedirects: 0 });
    expect(res.status()).toBe(303);
    expect(res.headers()['set-cookie'] ?? '').toContain('lang=en');
    await page.context().addCookies([{ name: 'lang', value: 'en', url: feBase }]);
    await page.goto(feBase + '/');
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  });
}
