import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 외부 연동 OAuth2 (D-057): /developer/apps 자가발급 → client_credentials 토큰 → /api/v1 읽기.
test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('개발자 앱 생성 → client_credentials 토큰 → 공개 API 호출', async ({ page, request }) => {
  const appName = `E2E앱 ${uniq()}`;
  await page.goto('/developer/apps', { waitUntil: 'networkidle' });
  await page.fill('form[action="/developer/apps"] input[name="name"]', appName);
  // 읽기 스코프 하나 선택(읽기는 즉시 활성)
  const readScope = page.locator('form[action="/developer/apps"] input[name="scopes"]').first();
  await readScope.check();
  const scopeVal = await readScope.getAttribute('value');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/developer/apps"] button[type="submit"]').click(),
  ]);

  // 생성 결과에서 client_id / client_secret 1회 노출 캡처
  const clientId = (await page.locator('tr:has-text("client_id") code').first().textContent())?.trim();
  const secret = (await page.locator('tr:has-text("client_secret") code').first().textContent())?.trim();
  expect(clientId, 'client_id 발급').toBeTruthy();
  expect(secret, 'client_secret 발급').toBeTruthy();

  // 토큰 발급 (client_credentials)
  const tokenRes = await request.post('/api/oauth/token', {
    form: { grant_type: 'client_credentials', client_id: clientId!, client_secret: secret!, scope: scopeVal! },
  });
  expect(tokenRes.status(), '토큰 발급 200').toBe(200);
  const tok = await tokenRes.json();
  expect(tok.access_token, 'access_token 존재').toBeTruthy();
  expect(tok.token_type).toBe('Bearer');

  // 토큰으로 공개 읽기 API 호출
  const apiRes = await request.get('/api/v1/boards', {
    headers: { Authorization: `Bearer ${tok.access_token}` },
  });
  expect(apiRes.status(), '인증된 API 200').toBe(200);

  // 토큰 없이는 거부(401/403)
  const noAuth = await request.get('/api/v1/boards');
  expect(noAuth.status(), '무인증은 거부').toBeGreaterThanOrEqual(400);

  // 정리: 앱 삭제
  await page.goto('/developer/apps', { waitUntil: 'networkidle' });
  const delBtn = page.locator(`form:has-text("삭제"), section:has-text("${appName}")`).locator('button:has-text("삭제")').first();
  if (await delBtn.count()) await Promise.all([page.waitForLoadState('networkidle'), delBtn.click()]).catch(() => {});
});
