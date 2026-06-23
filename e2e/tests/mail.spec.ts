import { test, expect } from '@playwright/test';
import { adminContext, registerUser, uniq } from '../helpers';

// 메일 발송 큐(D-027) + 다중 수신자 선택. SMTP 설정 환경에서만 의미 → 미설정이면 skip.
// (CI/자동기동 서버는 playwright.config webServer의 더미 SMTP env로 활성화됨)
test.use({ storageState: { cookies: [], origins: [] } });

test('관리자 메일 발송 → 선택한 여러 회원에게 큐 적재', async ({ browser, baseURL }) => {
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  const ctxA = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const ctxB = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const a = await ctxA.newPage();
  const b = await ctxB.newPage();

  try {
    // 수신 후보 2명 가입
    const ca = await registerUser(a);
    const cb = await registerUser(b);

    await admin.goto('/admin/mail', { waitUntil: 'networkidle' });
    const sendBtn = admin.locator('form[action="/admin/mail"] button[type="submit"]');
    if (await sendBtn.isDisabled()) {
      test.skip(true, 'SMTP 미설정(mailer 비활성) — 발송 버튼 비활성이라 skip');
    }

    // 전체 아님 + 방금 만든 두 회원의 체크박스만 선택(실수 대량발송 방지)
    for (const email of [ca.email, cb.email]) {
      await admin.locator(`label:has-text("${email}") input[name="ids"]`).check();
    }
    await admin.fill('input[name="subject"]', `E2E메일 ${uniq()}`);
    await admin.fill('textarea[name="body"]', 'E2E 다중 수신자 발송 큐 적재');
    await Promise.all([admin.waitForLoadState('networkidle'), sendBtn.click()]);

    // 2건 큐 적재 안내
    await expect(admin.getByText(/2건을 발송 큐에 등록/)).toBeVisible();
  } finally {
    await ctxA.close();
    await ctxB.close();
    await closeAdmin();
  }
});

test('받는 사람 미선택 시 안내', async ({ browser, baseURL }) => {
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  try {
    await admin.goto('/admin/mail', { waitUntil: 'networkidle' });
    const sendBtn = admin.locator('form[action="/admin/mail"] button[type="submit"]');
    if (await sendBtn.isDisabled()) test.skip(true, 'SMTP 미설정');
    await admin.fill('input[name="subject"]', `E2E빈수신 ${uniq()}`);
    await admin.fill('textarea[name="body"]', '수신자 미선택');
    await Promise.all([admin.waitForLoadState('networkidle'), sendBtn.click()]);
    await expect(admin.getByText(/받는 사람을 선택/)).toBeVisible();
  } finally {
    await closeAdmin();
  }
});
