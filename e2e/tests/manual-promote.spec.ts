import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq, registerUser } from '../helpers';

// 관리자가 회원을 수동으로 등업(그룹 부여)/강등(그룹 제거)하는 플로우 (D-058/D-048).
// 자동등업(promotions)과 별개 — 회원 상세에서 직접 그룹을 주고 뺀다.
test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('회원 수동 등업 → 이력 "수동" → 수동 강등 → 이력 "강등"', async ({ page, browser, baseURL }) => {
  const groupName = `E2E등업그룹 ${uniq()}`;

  // 1) 권한 그룹 생성 (이름 + cap 하나)
  await page.goto('/admin/roles', { waitUntil: 'networkidle' });
  const createForm = page.locator('form[action="/admin/roles"]');
  await createForm.locator('input[name="name"]').fill(groupName);
  const cap = createForm.locator('input[name="caps"]').first();
  if (await cap.count()) await cap.check();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    createForm.locator('button[type="submit"]').click(),
  ]);

  // 2) 대상 회원 가입(별도 컨텍스트 — 빈 storageState로 관리자 세션 오염 방지)
  const memberCtx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const cred = await registerUser(await memberCtx.newPage());
  await memberCtx.close();

  try {
    // 3) 회원 검색 → 상세 진입
    await page.goto(`/admin/members?q=${cred.username}`, { waitUntil: 'networkidle' });
    await Promise.all([
      page.waitForLoadState('networkidle'),
      page.locator(`a[href^="/admin/members/"]`, { hasText: cred.username }).first().click(),
    ]);
    await expect(page).toHaveURL(/\/admin\/members\/\d+/);

    // 4) 수동 등업: promote 폼에서 방금 만든 그룹 선택
    const promote = page.locator('form[action$="/promote"]');
    const pval = await promote.locator('option', { hasText: groupName }).first().getAttribute('value');
    expect(pval, '등업 대상 그룹이 선택지에 있어야 함').toBeTruthy();
    await promote.locator('select[name="group_id"]').selectOption(pval as string);
    await Promise.all([
      page.waitForLoadState('networkidle'),
      promote.locator('button[type="submit"]').click(),
    ]);
    // 등업 이력에 그룹 + "수동" 행
    await expect(
      page.locator('tr', { hasText: groupName }).filter({ hasText: '수동' }),
      '수동 등업 이력',
    ).toBeVisible();

    // 5) 수동 강등: demote 폼에서 그 그룹 제거
    const demote = page.locator('form[action$="/demote"]');
    const dval = await demote.locator('option', { hasText: groupName }).first().getAttribute('value');
    await demote.locator('select[name="group_id"]').selectOption(dval as string);
    await Promise.all([
      page.waitForLoadState('networkidle'),
      demote.locator('button[type="submit"]').click(),
    ]);
    await expect(
      page.locator('tr', { hasText: groupName }).filter({ hasText: '강등' }),
      '강등 이력',
    ).toBeVisible();
  } finally {
    // 정리: 그룹 삭제
    await page.goto('/admin/roles', { waitUntil: 'networkidle' }).catch(() => {});
    const gDel = page
      .locator(`form.role-card:has(input[value="${groupName}"]) button[formaction$="/delete"]`)
      .first();
    if (await gDel.count().catch(() => 0)) {
      await Promise.all([page.waitForLoadState('networkidle'), gDel.click()]).catch(() => {});
    }
  }
});
