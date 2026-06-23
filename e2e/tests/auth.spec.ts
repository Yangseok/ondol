import { test, expect } from '@playwright/test';
import { registerUser, login, logout, uniq } from '../helpers';

// 비로그인(익명) 컨텍스트에서 수행
test.use({ storageState: { cookies: [], origins: [] } });

test('회원가입 → 로그아웃 → 재로그인 → 로그아웃', async ({ page }) => {
  const creds = await registerUser(page);
  // 가입 직후 로그인 상태(헤더에 닉네임/로그아웃 노출)
  await page.goto('/');
  await expect(page.locator('a[href="/logout"]')).toBeVisible();

  await logout(page);
  await expect(page.locator('a[href="/login"]')).toBeVisible();

  await login(page, creds.username, creds.password);
  await page.goto('/');
  await expect(page.locator('a[href="/logout"]')).toBeVisible();
  await logout(page);
});

test('잘못된 비밀번호는 로그인 실패', async ({ page }) => {
  const creds = await registerUser(page);
  await logout(page);
  await login(page, creds.username, 'wrong-password-x');
  // 로그인 실패 → /login 에 머무르거나 에러 노출, 로그아웃 링크 없음
  await expect(page.locator('a[href="/logout"]')).toHaveCount(0);
});

test('중복 아이디는 가입 거부', async ({ page }) => {
  const name = uniq('dup');
  await registerUser(page, { username: name });
  await logout(page);
  // 같은 아이디로 재가입 시도
  await registerUser(page, { username: name });
  // 가입 실패 → 로그인 안 됨(로그아웃 링크 없음) 또는 register 페이지 유지
  const loggedIn = await page.locator('a[href="/logout"]').count();
  expect(loggedIn, '중복 아이디로 로그인 상태가 되면 안 됨').toBe(0);
});
