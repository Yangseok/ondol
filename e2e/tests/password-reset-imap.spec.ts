import { test, expect } from '@playwright/test';
import { registerUser, login, logout } from '../helpers';
import { imapConfigFromEnv, waitForEmailLink } from '../imap';

// 비밀번호 재설정 라운드트립(D-017): 재설정 메일을 IMAP으로 받아 토큰으로 새 비번 설정 → 새 비번 로그인.
// IMAP_* 환경변수 + 실제 SMTP 발송 환경에서만 의미 → 미설정 시 skip.
test.use({ storageState: { cookies: [], origins: [] } });

const imap = imapConfigFromEnv();

test('비밀번호 찾기 → IMAP 재설정 링크 → 새 비번 설정 → 새 비번 로그인', async ({ page }) => {
  test.skip(!imap, 'IMAP_* 미설정 — 비밀번호 재설정 라운드트립 skip');
  const cfg = imap!;
  const newPw = 'reset-pw-9988!';

  // 1) 가입(이메일 = IMAP 사서함) 후 로그아웃
  const creds = await registerUser(page, { email: cfg.mailbox });
  await logout(page);

  // 2) 비밀번호 찾기 요청
  await page.goto('/find-password', { waitUntil: 'networkidle' });
  const submit = page.locator('form[action="/find-password"] button[type="submit"]');
  test.skip(await submit.isDisabled(), 'SMTP 미설정 — 비밀번호 찾기 비활성');
  await page.fill('input[name="username"]', creds.username);
  await page.fill('input[name="email"]', creds.email);
  await Promise.all([page.waitForLoadState('networkidle'), submit.click()]);

  // 3) IMAP으로 재설정 메일 수신 → 링크 추출
  const link = await waitForEmailLink(cfg, {
    subject: '비밀번호 재설정',
    linkRe: /reset-password\?token=[A-Za-z0-9-]+/,
  });
  expect(link, '재설정 메일이 IMAP으로 도착해야 함').toBeTruthy();

  // 4) 재설정 링크 → 새 비번 입력
  await page.goto('/' + link, { waitUntil: 'networkidle' });
  await page.fill('input[name="password"]', newPw);
  await page.fill('input[name="password2"]', newPw);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/reset-password"] button[type="submit"]').click(),
  ]);

  // 5) 옛 비번 실패, 새 비번 성공
  await login(page, creds.username, creds.password);
  await expect(page.locator('a[href="/logout"]')).toHaveCount(0);
  await login(page, creds.username, newPw);
  await page.goto('/');
  await expect(page.locator('a[href="/logout"]')).toBeVisible();
});
