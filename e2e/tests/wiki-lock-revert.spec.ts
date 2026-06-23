import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { fillEditor, uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

async function editWiki(page, title: string, body: string, comment: string) {
  await page.goto(`/wiki/${encodeURIComponent(title)}/edit`, { waitUntil: 'networkidle' });
  if (await page.locator('input[name="title"]').count()) await page.fill('input[name="title"]', title);
  const ed = page.locator('#editor [contenteditable="true"]:visible').first();
  await ed.click();
  await page.keyboard.press('Control+A');
  await page.keyboard.press('Delete');
  await page.keyboard.type(body);
  if (await page.locator('input[name="comment"]').count()) await page.fill('input[name="comment"]', comment);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#wiki-form button.btn-primary[type="submit"]').click(),
  ]);
}

test('위키 문서 잠금/해제 + 이전 판으로 되돌리기', async ({ page }) => {
  const title = `E2E위키락_${uniq()}`;
  const v1 = '첫번째판 내용';
  const v2 = '두번째판 내용';

  // 2개 리비전 생성
  await editWiki(page, title, v1, '최초');
  await editWiki(page, title, v2, '수정');
  await page.goto(`/wiki/${encodeURIComponent(title)}`, { waitUntil: 'networkidle' });
  await expect(page.getByText(v2)).toBeVisible();

  // 문서 잠금
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action$="/lock"] button[type="submit"]').click(),
  ]);
  await expect(page.getByText('보호된 문서')).toBeVisible();

  // 잠금 해제
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action$="/lock"] button[type="submit"]').click(),
  ]);
  await expect(page.getByText('보호된 문서')).toHaveCount(0);

  // 히스토리에서 가장 오래된 판(첫번째)으로 되돌리기
  await page.goto(`/wiki/${encodeURIComponent(title)}/history`, { waitUntil: 'networkidle' });
  const revertForms = page.locator('form[action*="/revert/"]');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    revertForms.last().locator('button[type="submit"]').click(),
  ]);
  // 되돌린 후 본문이 v1
  await page.goto(`/wiki/${encodeURIComponent(title)}`, { waitUntil: 'networkidle' });
  await expect(page.getByText(v1)).toBeVisible();
});
