import { test, expect } from '@playwright/test';
import { adminContext, registerUser, writePost, uniq } from '../helpers';

// 자동등업(D-058): 규칙 생성 → 조건 충족 회원 → 재평가 → 등업 + 알림.
test.use({ storageState: { cookies: [], origins: [] } });

test('자동등업 규칙 → 조건 충족 회원 재평가 → 등업 알림', async ({ browser, baseURL }) => {
  const group = `E2E승급군 ${uniq()}`;
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  const ctxU = await browser.newContext({ baseURL });
  const user = await ctxU.newPage();
  user.on('dialog', (d) => d.accept());

  try {
    // 1) 대상 그룹 생성(고유 — 규칙/등업 식별용, 순위 3 = 회원(2)보다 위)
    await admin.goto('/admin/roles', { waitUntil: 'networkidle' });
    const cf = admin.locator('form[action="/admin/roles"]');
    await cf.locator('input[name="name"]').fill(group);
    await cf.locator('input[name="rank"]').fill('3');
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      cf.locator('button[type="submit"]').click(),
    ]);

    // 2) 승급 규칙: 대상=그룹, 최소 글 1 (자동)
    await admin.goto('/admin/promotions', { waitUntil: 'networkidle' });
    const rf = admin.locator('form[action="/admin/promotions"]:has(select[name="target_group_id"])');
    const optVal = await admin.locator(`select[name="target_group_id"] option`, { hasText: group }).getAttribute('value');
    await rf.locator('select[name="target_group_id"]').selectOption(optVal!);
    await rf.locator('input[name="min_posts"]').fill('1');
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      rf.locator('button[type="submit"]').click(),
    ]);

    // 3) 회원 가입 + 글 1건(조건 충족)
    await registerUser(user);
    await writePost(user, 'free', `E2E승급글 ${uniq()}`);

    // 4) 전체 재평가
    await admin.goto('/admin/promotions', { waitUntil: 'networkidle' });
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      admin.locator('form[action="/admin/promotions/reevaluate"] button[type="submit"]').click(),
    ]);

    // 5) 회원 알림함에 등업 알림
    await user.goto('/notifications', { waitUntil: 'networkidle' });
    await expect(user.getByText(/등업/)).toBeVisible();
    await expect(user.getByText(group)).toBeVisible();

    // 6) 정리: 규칙 삭제 → 그룹 삭제
    await admin.goto('/admin/promotions', { waitUntil: 'networkidle' });
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      admin.locator(`tr:has-text("${group}") form[action$="/delete"] button`).first().click(),
    ]);
    await admin.goto('/admin/roles', { waitUntil: 'networkidle' });
    const delBtn = admin.locator(`form.role-card:has(input[value="${group}"]) button[formaction$="/delete"]`).first();
    if (await delBtn.count()) {
      await Promise.all([admin.waitForLoadState('networkidle'), delBtn.click()]);
    }
  } finally {
    await ctxU.close();
    await closeAdmin();
  }
});
