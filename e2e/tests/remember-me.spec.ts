import { test, expect } from '@playwright/test';
import { registerUser, logout } from '../helpers';

// 자동로그인(D-017): "로그인 유지" 체크 시 세션 쿠키가 영속(만료일 미래)으로 발급된다.
test.use({ storageState: { cookies: [], origins: [] } });

test('로그인 유지 체크 시 영속 쿠키 발급', async ({ page, context }) => {
  const creds = await registerUser(page);
  await logout(page);

  // remember 체크하고 로그인
  await page.goto('/login', { waitUntil: 'networkidle' });
  await page.fill('input[name="username"]', creds.username);
  await page.fill('input[name="password"]', creds.password);
  await page.locator('input[name="remember"]').check();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button[type="submit"]').click(),
  ]);
  await expect(page.locator('a[href="/logout"]')).toBeVisible();

  // 세션 쿠키가 영속(expires가 미래의 실제 값, 세션쿠키 -1 아님)
  const cookies = await context.cookies();
  const persistent = cookies.filter((c) => c.expires && c.expires > Date.now() / 1000 + 60 * 60 * 24); // 1일 이상 미래
  expect(persistent.length, '30일짜리 영속 쿠키가 있어야 함').toBeGreaterThan(0);
});
