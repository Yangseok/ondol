import { Browser, Page, expect } from '@playwright/test';

export const ADMIN_USER = process.env.ADMIN_USER ?? 'admin';
export const ADMIN_PW = process.env.ADMIN_PW ?? 'admin123';

/**
 * 새 컨텍스트에 관리자를 직접 로그인시켜 반환.
 * 멀티 액터(관리자 + 신규 회원) 테스트에서 관리자 측을 **자체완결적으로** 로그인시켜,
 * 전역 캐시(storageState)에 의존하지 않게 하기 위한 헬퍼다.
 * (rBoard 세션은 정상 — 회원 가입/재로그인이 다른 세션을 무효화하지 않는다. 이 헬퍼는
 *  단지 테스트를 격리·자체완결적으로 만드는 용도다.)
 */
export async function adminContext(browser: Browser, baseURL?: string): Promise<{ page: Page; close: () => Promise<void> }> {
  const ctx = await browser.newContext({ baseURL });
  const page = await ctx.newPage();
  page.on('dialog', (d) => d.accept());
  await login(page, ADMIN_USER, ADMIN_PW);
  return { page, close: () => ctx.close() };
}

/** 고유 식별자 (테스트 간 충돌·잔재 구분용). */
export function uniq(prefix = ''): string {
  return `${prefix}${Date.now().toString(36)}${Math.floor(Math.random() * 1e4)}`;
}

/** 로그인. 성공 시 홈/이전 페이지로 이동한다. */
export async function login(page: Page, user: string, pw: string) {
  await page.goto('/login', { waitUntil: 'networkidle' });
  await page.fill('input[name="username"]', user);
  await page.fill('input[name="password"]', pw);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button[type="submit"], input[type="submit"]').first().click(),
  ]);
}

export async function logout(page: Page) {
  // 헤더의 로그아웃 링크(폼 또는 링크)
  const link = page.locator('a[href="/logout"], form[action="/logout"] button').first();
  if (await link.count()) {
    await Promise.all([page.waitForLoadState('networkidle'), link.click()]);
  }
}

/** 캡차("a + b = ?") 풀이 + 약관 동의 체크. 회원가입/게스트 폼 공용. */
export async function solveCaptcha(page: Page) {
  const cap = page.locator('input[name="captcha"]');
  if (await cap.count()) {
    const q = await page.locator('label:has(input[name="captcha"]) strong').first().textContent();
    const m = q?.match(/(\d+)\s*([+\-])\s*(\d+)/);
    if (m) {
      const ans = m[2] === '+' ? +m[1] + +m[3] : +m[1] - +m[3];
      await cap.fill(String(ans));
    }
  }
}

/** 일반회원 가입. 반환된 자격증명으로 로그인 가능. */
export async function registerUser(page: Page, base?: Partial<{ username: string; password: string; nickname: string; email: string }>) {
  const username = base?.username ?? uniq('e2euser');
  const password = base?.password ?? 'e2epass123!';
  const nickname = base?.nickname ?? username;
  const email = base?.email ?? `${username}@example.com`;

  await page.goto('/register', { waitUntil: 'networkidle' });
  await page.fill('input[name="username"]', username);
  await page.fill('input[name="password"]', password);
  await page.fill('input[name="password2"]', password);
  await page.fill('input[name="nickname"]', nickname);
  if (await page.locator('input[name="email"]').count()) await page.fill('input[name="email"]', email);
  await solveCaptcha(page);
  for (const name of ['agree_terms', 'agree_privacy']) {
    const c = page.locator(`input[name="${name}"]`);
    if (await c.count()) await c.check();
  }
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button[type="submit"], input[type="submit"]').first().click(),
  ]);
  return { username, password, nickname, email };
}

/**
 * Toast UI 에디터(#editor) 본문 입력.
 * 마크다운 모드로 시작하므로 "보이는" contenteditable만 타겟한다.
 * 폼 제출 시 onsubmit 핸들러가 editor.getHTML()을 hidden #content-field로 옮긴다.
 */
export async function fillEditor(page: Page, text: string) {
  await page.waitForTimeout(400); // 에디터 초기화 대기
  const body = page.locator('#editor [contenteditable="true"]:visible').first();
  await body.click();
  await page.keyboard.type(text);
  await page.waitForTimeout(150);
}

/** 게시판에 글을 작성하고 글 보기 URL(/post/{id})을 반환. */
export async function writePost(page: Page, boardSlug: string, title: string, body = '본문') {
  await page.goto(`/board/${boardSlug}/write`, { waitUntil: 'networkidle' });
  await page.fill('input[name="title"]', title);
  await fillEditor(page, body);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#post-form button.btn-primary[type="submit"]').click(),
  ]);
  return page.url();
}

/** 관리자 CSRF 토큰(쿠키 세션 기준) — 폼 클릭으로 제출하면 보통 불필요하나 직접 POST 시 사용. */
export async function csrfToken(page: Page, url: string): Promise<string> {
  await page.goto(url, { waitUntil: 'networkidle' });
  const v = await page.locator('input[name="csrf_token"]').first().getAttribute('value');
  return v ?? '';
}
