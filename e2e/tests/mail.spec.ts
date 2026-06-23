import { test, expect } from '@playwright/test';
import { adminContext, registerUser, uniq } from '../helpers';

// 메일 발송 큐(D-027). SMTP가 설정된 환경에서만 의미 → 미설정이면 skip.
// (CI/자동기동 서버는 playwright.config webServer의 더미 SMTP env로 활성화됨)
test.use({ storageState: { cookies: [], origins: [] } });

test('관리자 메일 발송 → 큐 적재(특정 회원 대상)', async ({ browser, baseURL }) => {
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  const ctxU = await browser.newContext({ baseURL });
  const user = await ctxU.newPage();

  try {
    // 수신 후보 회원 1명 가입(이메일 보유)
    const creds = await registerUser(user);

    await admin.goto('/admin/mail', { waitUntil: 'networkidle' });
    const sendBtn = admin.locator('form[action="/admin/mail"] button[type="submit"]');
    if (await sendBtn.isDisabled()) {
      test.skip(true, 'SMTP 미설정(mailer 비활성) — 발송 버튼 비활성이라 skip');
    }

    // 전체가 아니라 방금 만든 회원만 대상으로 선택(실수 대량발송 방지)
    const optVal = await admin
      .locator('select[name="target"] option', { hasText: creds.email })
      .getAttribute('value');
    await admin.locator('select[name="target"]').selectOption(optVal!);
    await admin.fill('input[name="subject"]', `E2E메일 ${uniq()}`);
    await admin.fill('textarea[name="body"]', 'E2E 발송 큐 적재 테스트');
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      sendBtn.click(),
    ]);

    // 큐 적재 성공 안내
    await expect(admin.getByText(/발송 큐에 등록/)).toBeVisible();
  } finally {
    await ctxU.close();
    await closeAdmin();
  }
});
