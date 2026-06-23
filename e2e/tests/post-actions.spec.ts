import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { writePost, uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

async function deletePost(page, postUrl: string) {
  await page.goto(postUrl, { waitUntil: 'networkidle' });
  const del = page.locator('form[action^="/post/"][action$="/delete"] button[type="submit"]').first();
  if (await del.count()) await Promise.all([page.waitForLoadState('networkidle'), del.click()]);
}

test('추천 버튼 — 본인 글은 읽기전용(투표 게이팅)', async ({ page }) => {
  // 앱 정책상 작성자 본인은 자기 글에 투표할 수 없다(user.id != post.user_id) → 투표 폼 미노출, 읽기전용 카운트.
  // (타인이 투표하는 실제 표 반영은 cargo 통합 테스트가 커버)
  const postUrl = await writePost(page, 'free', `E2E추천 ${uniq()}`);
  await expect(page.locator('form[action$="/vote"]')).toHaveCount(0);
  await expect(page.locator('.vote-bar')).toContainText('👍');
  await deletePost(page, postUrl);
});

test('스크랩 → /scraps 노출 → 스크랩 취소', async ({ page }) => {
  const title = `E2E스크랩 ${uniq()}`;
  const postUrl = await writePost(page, 'free', title);
  // 스크랩
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action$="/scrap"] button[type="submit"]').click(),
  ]);
  await page.goto('/scraps', { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toBeVisible();
  // 취소(토글)
  await page.goto(postUrl, { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action$="/scrap"] button[type="submit"]').click(),
  ]);
  await page.goto('/scraps', { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toHaveCount(0);
  await deletePost(page, postUrl);
});

test('임시저장 → /drafts 노출 → 초안 삭제', async ({ page }) => {
  await page.goto('/board/free/write', { waitUntil: 'networkidle' });
  const title = `E2E초안 ${uniq()}`;
  await page.fill('input[name="title"]', title);
  // 본문 입력
  const body = page.locator('#editor [contenteditable="true"]:visible').first();
  await body.click();
  await page.keyboard.type('초안 본문');
  // 임시저장 버튼(name=save_draft)
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#post-form button[name="save_draft"]').click(),
  ]);
  await page.goto('/drafts', { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toBeVisible();
  // 초안 삭제
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${title}") form[action$="/delete"] button, li:has-text("${title}") form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.getByText(title)).toHaveCount(0);
});

test('대댓글(답글) 작성', async ({ page }) => {
  const postUrl = await writePost(page, 'free', `E2E대댓글 ${uniq()}`);
  // 원댓글 (메인 댓글 폼 #comment-form 명시 — 댓글이 생기면 /comment/{id}/like·delete 폼도 생겨 혼동되므로)
  await page.goto(postUrl, { waitUntil: 'networkidle' });
  await page.locator('#comment-form textarea[name="content"]').fill('원댓글');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#comment-form button[type="submit"]').click(),
  ]);
  // 답글 링크 클릭(네비게이션) → 답글 모드(parent_id) → 작성
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('a.reply-link').first().click(),
  ]);
  await page.waitForTimeout(300);
  const reply = `E2E답글내용 ${uniq()}`;
  await page.locator('#comment-form textarea[name="content"]').fill(reply);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#comment-form button[type="submit"]').click(),
  ]);
  await expect(page.getByText(reply)).toBeVisible();
  await deletePost(page, postUrl);
});

test('게시글 다른 게시판으로 복사', async ({ page }) => {
  const title = `E2E복사 ${uniq()}`;
  const postUrl = await writePost(page, 'free', title);
  // 복사 대상: 다른 게시판(qna) 선택 후 복사 버튼(formaction=/copy)
  const sel = page.locator('form.move-form select[name="board_id"]');
  await sel.selectOption({ label: '질문답변' }).catch(() => {});
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form.move-form button[formaction$="/copy"]').click(),
  ]);
  // qna 게시판에 복사본 존재
  await page.goto('/board/qna', { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toBeVisible();
  // 정리: 원본 + 복사본 삭제
  await deletePost(page, postUrl);
  await page.goto('/board/qna', { waitUntil: 'networkidle' });
  const link = page.getByRole('link', { name: new RegExp(title.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')) }).first();
  if (await link.count()) {
    await link.click();
    await page.waitForLoadState('networkidle');
    await page.locator('form[action^="/post/"][action$="/delete"] button[type="submit"]').first().click();
  }
});
