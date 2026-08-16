import { Browser, Locator, Page, expect } from '@playwright/test';

export const ADMIN_USER = process.env.ADMIN_USER ?? 'admin';
export const ADMIN_PW = process.env.ADMIN_PW ?? 'admin123';

/**
 * 새 컨텍스트에 관리자를 직접 로그인시켜 반환.
 * 멀티 액터(관리자 + 신규 회원) 테스트에서 쓴다. 이때 spec의 `test.use`는 **빈 storageState**여야 한다.
 *
 * 왜: `test.use({ storageState: ADMIN_STATE })`로 두면 `browser.newContext()`가 그 storageState를
 * 상속해 회원 컨텍스트에도 관리자 쿠키가 섞인다. 그 상태에서 회원 가입이 일어나면 가입 핸들러의
 * `session.cycle_id()`가 공유된 관리자 세션을 갈아치워 관리자가 로그아웃된 것처럼 보인다(테스트 한정
 * 컨텍스트 오염 — Ondol 세션 자체는 정상). 그래서 spec은 빈 storageState로 두고 관리자는 이 헬퍼로,
 * 회원은 별도 newContext로 만들어 세션을 깔끔히 분리한다.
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

/**
 * 폼 제출 버튼을 눌러 **서버가 POST 를 처리한 뒤** 렌더가 끝날 때까지 기다린다 (D-138).
 *
 * 예전에는 `Promise.all([page.waitForLoadState('networkidle'), click()])` 을 썼는데,
 * `waitForLoadState` 는 **현재 페이지 상태**를 보므로 클릭 시점에 이미 idle 이면
 * 요청이 서버에 닿기도 전에 즉시 resolve 한다. 그래서 뒤따르는 단언이 갱신 전 화면을 보고
 * 산발적으로 실패했다 — CI 가 초록이었던 것은 타이밍 운이었을 뿐이다.
 *
 * `waitForNavigation` 은 **호출 이후에 시작되는** 내비게이션을 기다리므로 이 문제가 없다.
 * 폼 POST 든 링크 GET 든 동일하게 동작한다(로그아웃처럼 GET 인 곳도 있다).
 */
export async function submitForm(page: Page, locator: Locator) {
  // 제출 방식이 두 가지다 — 폼 POST/링크 GET 은 **내비게이션**을, htmx 아일랜드(D-076)는
  // 내비게이션 없이 **부분 갱신**을 한다. 둘 중 먼저 일어나는 쪽을 기다린다.
  const settled = Promise.any([
    page.waitForNavigation({ timeout: 15_000 }),
    page.waitForResponse((r) => r.request().method() === 'POST', { timeout: 15_000 }),
  ]).catch(() => undefined);
  await locator.click();
  await settled;
  await page.waitForLoadState('networkidle');
}

/** 로그인. 성공 시 홈/이전 페이지로 이동한다. */
export async function login(page: Page, user: string, pw: string) {
  await page.goto('/login', { waitUntil: 'networkidle' });
  await page.fill('input[name="username"]', user);
  await page.fill('input[name="password"]', pw);
  await submitForm(page, page.locator('button[type="submit"], input[type="submit"]').first());
}

export async function logout(page: Page) {
  // 헤더의 로그아웃 링크(폼 또는 링크)
  const link = page.locator('a[href="/logout"], form[action="/logout"] button').first();
  if (await link.count()) {
    await submitForm(page, link);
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
  await submitForm(page, page.locator('#post-form button.btn-primary[type="submit"]'));
  return page.url();
}

/**
 * 게시판이 없으면 관리자 UI로 만든다(스킨 지정 가능) — 있으면 그대로 통과.
 * CI의 신선한 DB에는 시드 3종(notice/free/qna)만 있어, blog/picture처럼 dev DB에만
 * 있던 보드를 쓰는 테스트는 이 함수로 자기 상태를 스스로 준비한다. 관리자 세션 필요.
 */
export async function ensureBoard(page: Page, slug: string, name: string, skin?: string) {
  // 없는 보드는 404가 아니라 홈으로 302라, 리다이렉트를 따라가지 않고 상태를 본다
  const res = await page.request.get(`/board/${slug}`, { maxRedirects: 0 });
  if (res.status() === 200) return;
  await page.goto('/admin/boards/new', { waitUntil: 'networkidle' });
  await page.fill('input[name="slug"]', slug);
  await page.fill('input[name="name"]', name);
  if (skin) await page.selectOption('select[name="skin"]', skin);
  await submitForm(page, page.locator('button.btn-primary[type="submit"]'));
}

/**
 * AI 관리자 보조(admin_assist) 배정이 없으면 더미 프리셋을 만들어 배정한다 — 있으면 통과.
 * ai_enabled(폼의 ✨ 버튼)는 admin_assist 배정 존재만 보므로(D-071) 실제 키/호출은 불필요.
 * 관리자 세션 필요.
 */
export async function ensureAdminAssist(page: Page) {
  await page.goto('/admin/ai', { waitUntil: 'networkidle' });
  const assign = page.locator('form.ai-assign-row:has(input[name="purpose"][value="admin_assist"])');
  const current = await assign.locator('select[name="preset_id"]').inputValue();
  if (current !== '0') return; // 이미 배정됨
  // 프리셋이 하나도 없으면 생성 (생성 폼은 details 안에 접혀 있음 → 먼저 연다)
  const presetForm = page.locator('form[action="/admin/ai/preset"]');
  if ((await assign.locator('select[name="preset_id"] option').count()) <= 1) {
    await page
      .locator('details.ai-preset:has(form[action="/admin/ai/preset"]) > summary')
      .click();
    await presetForm.locator('input[name="name"]').fill('e2e-dummy');
    await presetForm.locator('input[name="model"]').fill('e2e-model');
    await presetForm.locator('input[name="base_url"]').fill('http://127.0.0.1:9/v1');
    await Promise.all([
      page.waitForLoadState('networkidle'),
      presetForm.locator('button[type="submit"]').click(),
    ]);
  }
  const row = page.locator('form.ai-assign-row:has(input[name="purpose"][value="admin_assist"])');
  await row.locator('select[name="preset_id"]').selectOption({ index: 1 });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    row.locator('button[type="submit"]').click(),
  ]);
}

/** 관리자 CSRF 토큰(쿠키 세션 기준) — 폼 클릭으로 제출하면 보통 불필요하나 직접 POST 시 사용. */
export async function csrfToken(page: Page, url: string): Promise<string> {
  await page.goto(url, { waitUntil: 'networkidle' });
  const v = await page.locator('input[name="csrf_token"]').first().getAttribute('value');
  return v ?? '';
}

/**
 * SNS 마케팅 용도(purpose=social)에 AI 프리셋을 배정한다 — `ensureAdminAssist` 와 같은 방식.
 *
 * 배정이 없으면 작성 화면에 생성 버튼이 아예 뜨지 않으므로(D-253), AI 흐름을 보는 스펙은
 * 이걸 먼저 부른다. 프리셋의 base_url 은 죽은 주소라 **생성은 실패**하지만,
 * 이 스펙이 확인하는 것은 "버튼이 뜨고 눌리는가"이지 모델 응답이 아니다.
 */
export async function ensureSocialAi(page: Page) {
  await page.goto('/admin/ai', { waitUntil: 'networkidle' });
  const assign = page.locator('form.ai-assign-row:has(input[name="purpose"][value="social"])');
  const current = await assign.locator('select[name="preset_id"]').inputValue();
  if (current !== '0') return; // 이미 배정됨
  const presetForm = page.locator('form[action="/admin/ai/preset"]');
  if ((await assign.locator('select[name="preset_id"] option').count()) <= 1) {
    await page
      .locator('details.ai-preset:has(form[action="/admin/ai/preset"]) > summary')
      .click();
    await presetForm.locator('input[name="name"]').fill('e2e-social');
    await presetForm.locator('input[name="model"]').fill('e2e-model');
    await presetForm.locator('input[name="base_url"]').fill('http://127.0.0.1:9/v1');
    await Promise.all([
      page.waitForLoadState('networkidle'),
      presetForm.locator('button[type="submit"]').click(),
    ]);
  }
  const row = page.locator('form.ai-assign-row:has(input[name="purpose"][value="social"])');
  await row.locator('select[name="preset_id"]').selectOption({ index: 1 });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    row.locator('button[type="submit"]').click(),
  ]);
}

/** SNS 마케팅 용도 배정을 해제한다(미배정 상태를 보는 스펙용). */
export async function clearSocialAi(page: Page) {
  await page.goto('/admin/ai', { waitUntil: 'networkidle' });
  const row = page.locator('form.ai-assign-row:has(input[name="purpose"][value="social"])');
  await row.locator('select[name="preset_id"]').selectOption('0');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    row.locator('button[type="submit"]').click(),
  ]);
}

/** SNS 채널(텔레그램) 하나를 보장한다 — 작성 화면에 채널 체크박스가 있어야 발행 폼이 성립한다. */
export async function ensureSocialChannel(page: Page, label = 'e2e-telegram') {
  await page.goto('/admin/social/accounts', { waitUntil: 'networkidle' });
  if (await page.getByText(label, { exact: false }).count()) return;
  const form = page.locator('form[action="/admin/social/accounts"]');
  await form.locator('select[name="kind"]').selectOption('telegram');
  await form.locator('input[name="label"]').fill(label);
  await form.locator('input[name="credential"]').fill('123456:e2e-dummy-token');
  await form.locator('input[name="target"]').fill('@e2e_dummy');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    form.locator('button[type="submit"]').click(),
  ]);
  // 등록은 여러 이유로 조용히 거부된다(`?error=secret|target|input`). 여기서 확인하지 않으면
  // 실패가 30초 뒤 **다른 테스트의 `nochannel` 타임아웃**으로 나타나 원인이 안 보인다 (D-255).
  await expect(page.getByText(label, { exact: false }).first(), 'SNS 채널 등록 실패')
    .toBeVisible();
}
