import { test, expect } from '@playwright/test';
import { adminContext, fillEditor, registerUser, uniq } from '../helpers';

// 관리자 + 회원 혼합 → 관리자는 신규 로그인 컨텍스트(adminContext) 사용(가입에도 세션 유지). D-047.
test.use({ storageState: { cookies: [], origins: [] } });

async function setApproval(admin, on: boolean) {
  await admin.goto('/admin/settings', { waitUntil: 'networkidle' });
  const box = admin.locator('input[name="wiki_require_approval"]');
  if (on) await box.check(); else await box.uncheck();
  await Promise.all([
    admin.waitForLoadState('networkidle'),
    admin.locator('form[action="/admin/settings"] button[type="submit"]').first().click(),
  ]);
}

test('위키 승인 워크플로 — 비관리자 편집 대기 → 관리자 승인 후 반영', async ({ browser, baseURL }) => {
  const title = `E2E승인위키_${uniq()}`;
  const orig = '관리자 최초 본문';
  const userEdit = `회원 수정본문 ${uniq()}`;

  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  const ctxU = await browser.newContext({ baseURL });
  const user = await ctxU.newPage();
  user.on('dialog', (d) => d.accept());

  try {
    // 관리자: 문서 생성(존재해야 승인 대상)
    await admin.goto(`/wiki/${encodeURIComponent(title)}/edit`, { waitUntil: 'networkidle' });
    if (await admin.locator('input[name="title"]').count()) await admin.fill('input[name="title"]', title);
    await fillEditor(admin, orig);
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      admin.locator('#wiki-form button.btn-primary[type="submit"]').click(),
    ]);

    await setApproval(admin, true);
    await registerUser(user); // level 2 → 편집 가능, 비관리자

    // 회원이 기존 문서 편집 → 승인 대기(본문 미반영)
    await user.goto(`/wiki/${encodeURIComponent(title)}/edit`, { waitUntil: 'networkidle' });
    const ed = user.locator('#editor [contenteditable="true"]:visible').first();
    await ed.click();
    await user.keyboard.press('Control+A');
    await user.keyboard.press('Delete');
    await user.keyboard.type(userEdit);
    await Promise.all([
      user.waitForLoadState('networkidle'),
      user.locator('#wiki-form button.btn-primary[type="submit"]').click(),
    ]);
    await expect(user.getByText('승인 대기')).toBeVisible();

    // 아직 본문은 원본
    await admin.goto(`/wiki/${encodeURIComponent(title)}`, { waitUntil: 'networkidle' });
    await expect(admin.getByText(orig)).toBeVisible();
    await expect(admin.getByText(userEdit)).toHaveCount(0);

    // 관리자 승인 큐 → 승인
    await admin.goto('/admin/wiki', { waitUntil: 'networkidle' });
    await expect(admin.getByText(title)).toBeVisible();
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      admin.locator('form[action*="/approve"] button[type="submit"]').first().click(),
    ]);

    // 승인 후 본문 반영
    await admin.goto(`/wiki/${encodeURIComponent(title)}`, { waitUntil: 'networkidle' });
    await expect(admin.getByText(userEdit)).toBeVisible();
  } finally {
    await setApproval(admin, false); // 설정 원복
    await ctxU.close();
    await closeAdmin();
  }
});
