import { test, expect } from '@playwright/test';
import { adminContext, registerUser, writePost, uniq } from '../helpers';

// 읽기 레벨 게이팅 (D-019): read_level 높은 게시판은 저레벨 회원이 "글 보기"를 못 한다(관리자는 가능).
// (목록 노출은 list_level, 글 열람은 read_level — 별개 컬럼)
test.use({ storageState: { cookies: [], origins: [] } });

test('읽기 레벨 게이팅 — 저레벨 회원은 고레벨 게시판 열람 불가', async ({ browser, baseURL }) => {
  const slug = 'e2erl' + uniq().toLowerCase().replace(/[^a-z0-9]/g, '');
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  const ctxU = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const user = await ctxU.newPage();
  user.on('dialog', (d) => d.accept());

  try {
    // 게시판 생성
    await admin.goto('/admin/boards/new', { waitUntil: 'networkidle' });
    await admin.fill('input[name="slug"]', slug);
    await admin.fill('input[name="name"]', `E2E읽기제한 ${slug}`);
    await Promise.all([admin.waitForLoadState('networkidle'), admin.locator('button.btn-primary[type="submit"]').click()]);

    // 읽기 레벨을 높게(예: 5) 수정
    await admin.goto('/admin/boards', { waitUntil: 'networkidle' });
    await admin.locator(`tr:has-text("${slug}") a[href$="/edit"]`).first().click();
    await admin.waitForLoadState('networkidle');
    await admin.locator('select[name="read_level"]').selectOption('5');
    await Promise.all([admin.waitForLoadState('networkidle'), admin.locator('button.btn-primary[type="submit"]').click()]);

    // 관리자가 글 하나 작성
    const postUrl = await writePost(admin, slug, `E2E읽기제한글 ${uniq()}`, '제한 본문');
    expect(postUrl).toMatch(/\/post\/\d+/);

    // 일반회원(level 2): 글 보기 시도 → 차단(게시판으로 리다이렉트 + 안내)
    await registerUser(user);
    await user.goto(postUrl, { waitUntil: 'networkidle' });
    await expect(user.getByText(/레벨\s*5\s*이상/)).toBeVisible();
    await expect(user.getByText('제한 본문')).toHaveCount(0);

    // 관리자: 글 열람 가능(본문 노출)
    await admin.goto(postUrl, { waitUntil: 'networkidle' });
    await expect(admin.getByText('제한 본문')).toBeVisible();

    // 정리
    await admin.goto('/admin/boards', { waitUntil: 'networkidle' });
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      admin.locator(`tr:has-text("${slug}") form[action$="/delete"] button`).first().click(),
    ]);
  } finally {
    await ctxU.close();
    await closeAdmin();
  }
});
