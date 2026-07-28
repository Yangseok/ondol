import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// OAuth2 심화 (D-057): 쓰기 스코프 승인 워크플로 + 토큰 introspect/revoke.
test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

async function createApp(page, name: string, scopeValue: string) {
  await page.goto('/developer/apps', { waitUntil: 'networkidle' });
  const f = page.locator('form[action="/developer/apps"]');
  await f.locator('input[name="name"]').fill(name);
  await f.locator(`input[name="scopes"][value="${scopeValue}"]`).check();
  await Promise.all([page.waitForLoadState('networkidle'), f.locator('button[type="submit"]').click()]);
  const clientId = (await page.locator('tr:has-text("client_id") code').first().textContent())?.trim();
  const secret = (await page.locator('tr:has-text("client_secret") code').first().textContent())?.trim();
  return { clientId: clientId!, secret: secret! };
}

test('쓰기 스코프 승인 워크플로 — 생성 시 대기 → 관리자 승인 → 부여', async ({ page }) => {
  const name = `E2E쓰기앱 ${uniq()}`;
  await createApp(page, name, 'board:write'); // 쓰기 스코프 → 승인 대기

  // 개발자 앱 목록에 "승인 대기" 표시
  await page.goto('/developer/apps', { waitUntil: 'networkidle' });
  const card = page.locator('section,article,div', { hasText: name }).first();
  await expect(page.getByText(/승인 대기/)).toBeVisible();

  // 관리자: 해당 앱 스코프 승인
  await page.goto('/admin/api', { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${name}") form[action$="/approve"] button`).first().click(),
  ]);

  // 승인 후 개발자 앱에서 board:write가 부여됨(대기 아님)
  await page.goto('/developer/apps', { waitUntil: 'networkidle' });
  await expect(page.locator('.badge', { hasText: 'board:write' }).first()).toBeVisible();
});

test('토큰 introspect 활성 → revoke → 비활성', async ({ page, request }) => {
  const name = `E2E토큰앱 ${uniq()}`;
  const { clientId, secret } = await createApp(page, name, 'board:read');

  // 토큰 발급
  const tokRes = await request.post('/api/oauth/token', {
    form: { grant_type: 'client_credentials', client_id: clientId, client_secret: secret, scope: 'board:read' },
  });
  expect(tokRes.status()).toBe(200);
  const token = (await tokRes.json()).access_token as string;

  // introspect/revoke 는 클라이언트 인증을 요구한다 (D-147) — 토큰만으로는 401.
  const auth = { client_id: clientId, client_secret: secret };

  // 인증 없이 호출하면 거부되는지부터 확인 (남의 토큰 캐내기 차단)
  const unauth = await request.post('/api/oauth/introspect', { form: { token } });
  expect(unauth.status(), '인증 없는 introspect 거부').toBe(401);

  // introspect → active true
  let intro = await request.post('/api/oauth/introspect', { form: { token, ...auth } });
  expect((await intro.json()).active, 'introspect 활성').toBe(true);

  // revoke
  const rev = await request.post('/api/oauth/revoke', { form: { token, ...auth } });
  expect(rev.status()).toBeLessThan(400);

  // introspect → active false
  intro = await request.post('/api/oauth/introspect', { form: { token, ...auth } });
  expect((await intro.json()).active, 'revoke 후 비활성').toBe(false);

  // revoke된 토큰으로 API 호출 → 거부
  const api = await request.get('/api/v1/boards', { headers: { Authorization: `Bearer ${token}` } });
  expect(api.status(), 'revoke된 토큰 거부').toBeGreaterThanOrEqual(400);
});
