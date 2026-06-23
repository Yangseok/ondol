import { test, expect } from '@playwright/test';
import { adminContext, registerUser, login, uniq } from '../helpers';

// 이메일 인증 게이팅(D-022) + 비밀번호 찾기 요청(D-017).
// 토큰 완료 라운드트립은 `email-verify-imap.spec.ts`가 IMAP으로 실제 메일을 받아 검증한다(환경변수 게이트).
//
// 주의: storageState는 빈 값으로 두고 관리자는 adminContext로 만든다. test.use가 ADMIN_STATE면
// browser.newContext()가 그 storageState를 상속해 회원 컨텍스트에 관리자 쿠키가 섞인다(세션 오염).

test.describe('이메일 인증 가입 게이팅', () => {
  test.use({ storageState: { cookies: [], origins: [] } });

  test('인증 필수 설정 시 미인증 계정은 로그인 차단', async ({ browser, baseURL }) => {
    const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
    // 관리자: 이메일 인증 가입 ON
    async function setVerify(on: boolean) {
      await admin.goto('/admin/settings', { waitUntil: 'networkidle' });
      const box = admin.locator('input[name="require_email_verification"]');
      if (on) await box.check(); else await box.uncheck();
      await Promise.all([
        admin.waitForLoadState('networkidle'),
        admin.locator('form[action="/admin/settings"] button[type="submit"]').first().click(),
      ]);
      // 저장 반영 확인
      await admin.goto('/admin/settings', { waitUntil: 'networkidle' });
      await expect(admin.locator('input[name="require_email_verification"]')).toBeChecked({ checked: on });
    }
    await setVerify(true);

    const ctx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
    const user = await ctx.newPage();
    try {
      // 가입은 성공하되(메일 발송 실패는 무시됨) 미인증 상태
      const creds = await registerUser(user);
      // 로그아웃 상태에서 로그인 시도 → 인증 미완료로 차단
      await login(user, creds.username, creds.password);
      await expect(user.locator('a[href="/logout"]')).toHaveCount(0);
      await expect(user.getByText(/이메일 인증/)).toBeVisible();
    } finally {
      await ctx.close();
      await setVerify(false); // 설정 원복
      await closeAdmin();
    }
  });
});

test.describe('비밀번호 찾기 요청', () => {
  test.use({ storageState: { cookies: [], origins: [] } });

  test('가입 회원 아이디+이메일로 재설정 링크 요청', async ({ page, context }) => {
    const creds = await registerUser(page);
    // 로그아웃
    await page.goto('/logout', { waitUntil: 'networkidle' });

    await page.goto('/find-password', { waitUntil: 'networkidle' });
    const submit = page.locator('form[action="/find-password"] button[type="submit"]');
    if (await submit.isDisabled()) {
      test.skip(true, 'SMTP 미설정 — 비밀번호 찾기 버튼 비활성이라 skip');
    }
    await page.fill('input[name="username"]', creds.username);
    await page.fill('input[name="email"]', creds.email);
    await Promise.all([
      page.waitForLoadState('networkidle'),
      submit.click(),
    ]);
    // 요청 접수 안내(보안상 존재 여부와 무관하게 동일 안내일 수 있음)
    await expect(page.locator('.success')).toContainText(/메일|링크|보냈/);
  });
});
