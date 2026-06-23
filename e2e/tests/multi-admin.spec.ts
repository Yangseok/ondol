import { test, expect } from '@playwright/test';
import { adminContext, registerUser, writePost, uniq } from '../helpers';

// 게시판 다중 관리자 (D-049): 부관리자로 지정된 회원은 그 게시판에서 관리자 권한(예: 읽기레벨 우회).
test.use({ storageState: { cookies: [], origins: [] } });

test('부관리자는 그 게시판의 읽기레벨 제한 글도 열람 가능', async ({ browser, baseURL }) => {
  const slug = 'e2ema' + uniq().toLowerCase().replace(/[^a-z0-9]/g, '');
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  const ctxM = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const manager = await ctxM.newPage();
  manager.on('dialog', (d) => d.accept());

  try {
    // 부관리자가 될 회원 가입(아이디 확보)
    const mcreds = await registerUser(manager);

    // 게시판 생성
    await admin.goto('/admin/boards/new', { waitUntil: 'networkidle' });
    await admin.fill('input[name="slug"]', slug);
    await admin.fill('input[name="name"]', `E2E부관리자 ${slug}`);
    await Promise.all([admin.waitForLoadState('networkidle'), admin.locator('button.btn-primary[type="submit"]').click()]);

    // 게시판 수정: read_level 높이고(5) 부관리자 지정
    await admin.goto('/admin/boards', { waitUntil: 'networkidle' });
    await admin.locator(`tr:has-text("${slug}") a[href$="/edit"]`).first().click();
    await admin.waitForLoadState('networkidle');
    await admin.locator('select[name="read_level"]').selectOption('5');
    await admin.locator('input[name="manager"]').fill(mcreds.username);
    await Promise.all([admin.waitForLoadState('networkidle'), admin.locator('button.btn-primary[type="submit"]').click()]);

    // 관리자가 제한 글 작성
    const postUrl = await writePost(admin, slug, `E2E부관리자글 ${uniq()}`, '부관리자 전용 본문');

    // 부관리자 회원: read_level 5 제한이어도 본인이 부관리자인 게시판이라 열람 가능
    await manager.goto(postUrl, { waitUntil: 'networkidle' });
    await expect(manager.getByText('부관리자 전용 본문')).toBeVisible();

    // 정리
    await admin.goto('/admin/boards', { waitUntil: 'networkidle' });
    await Promise.all([admin.waitForLoadState('networkidle'), admin.locator(`tr:has-text("${slug}") form[action$="/delete"] button`).first().click()]);
  } finally {
    await ctxM.close();
    await closeAdmin();
  }
});
