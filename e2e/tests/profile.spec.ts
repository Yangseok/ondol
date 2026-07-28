import { test, expect } from '@playwright/test';
import { registerUser, login, logout, uniq } from '../helpers';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const AVATAR = path.join(__dirname, '..', 'fixtures', 'avatar.png');

// 익명 컨텍스트에서 신규 회원을 만들어 자신의 프로필을 다룬다(관리자 계정 비손상).
test.use({ storageState: { cookies: [], origins: [] } });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('프로필 수정 — 닉네임 변경', async ({ page }) => {
  const creds = await registerUser(page);
  await page.goto('/profile', { waitUntil: 'networkidle' });
  const newNick = 'NICK' + uniq();
  await page.fill('input[name="nickname"]', newNick);
  await page.fill('input[name="current_password"]', creds.password);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/profile"] button[type="submit"]').click(),
  ]);
  // 반영 확인: 프로필 폼의 닉네임 값
  await page.goto('/profile', { waitUntil: 'networkidle' });
  await expect(page.locator('input[name="nickname"]')).toHaveValue(newNick);
});

test('프로필 아바타 업로드', async ({ page }) => {
  await registerUser(page);
  await page.goto('/profile', { waitUntil: 'networkidle' });
  // onchange=submit 이라 파일 선택 시 자동 업로드 → 업로드 POST 응답까지 대기(레이스 방지)
  await Promise.all([
    page.waitForResponse((r) => r.url().includes('/profile/avatar')),
    page.locator('form[action^="/profile/avatar"] input[type="file"]').setInputFiles(AVATAR),
  ]);
  // 업로드된 아바타 이미지 노출(/uploads/avatar/...)
  await page.goto('/profile', { waitUntil: 'networkidle' });
  await expect(page.locator('img.avatar-lg')).toBeVisible();
  await expect(page.locator('img.avatar-lg')).toHaveAttribute('src', /\/uploads\/.+/);
});

test('비밀번호 변경 → 새 비밀번호로 재로그인', async ({ page }) => {
  const creds = await registerUser(page);
  const newPw = 'newpw456!';
  await page.goto('/profile', { waitUntil: 'networkidle' });
  await page.fill('input[name="new_password"]', newPw);
  await page.fill('input[name="new_password2"]', newPw);
  await page.fill('input[name="current_password"]', creds.password);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/profile"] button[type="submit"]').click(),
  ]);

  await logout(page);
  // 옛 비밀번호 실패
  await login(page, creds.username, creds.password);
  await expect(page.locator('a[href="/logout"]')).toHaveCount(0);
  // 새 비밀번호 성공
  await login(page, creds.username, newPw);
  await page.goto('/');
  await expect(page.locator('a[href="/logout"]')).toBeVisible();
});

test('회원 탈퇴 → 세션 종료(로그아웃)', async ({ page }) => {
  // 탈퇴는 유예(grace) 소프트삭제(D-023): 처리 즉시 session.flush()로 로그아웃되고 홈으로 이동한다.
  // (유예 기간 중 재로그인하면 탈퇴 철회되는 정책이라 "로그인 불가"는 단언하지 않음)
  const creds = await registerUser(page);
  await page.goto('/profile', { waitUntil: 'networkidle' });
  await page.locator('form[action="/profile/delete"] input[name="password"]').fill(creds.password);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/profile/delete"] button[type="submit"]').click(),
  ]);
  // 탈퇴 직후 로그아웃 상태(헤더에 로그인 링크) — 홈으로 리다이렉트.
  // 홈 본문(설문 박스 등)에도 로그인 링크가 있을 수 있으므로 헤더로 한정한다.
  expect(new URL(page.url()).pathname).toBe('/');
  await expect(page.locator('header a[href="/login"]').first()).toBeVisible();
  await expect(page.locator('a[href="/logout"]')).toHaveCount(0);
});
