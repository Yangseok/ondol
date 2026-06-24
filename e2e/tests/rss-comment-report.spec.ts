import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq, writePost, registerUser } from '../helpers';

// RSS 피드(D-041) + 댓글 신고(reports). 관리자 단독 컨텍스트로 검증(자기 글/댓글 신고도 가능).
test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('게시판 RSS 피드 — 작성한 글이 item으로 노출 (D-041)', async ({ page, request }) => {
  const title = `E2E_RSS_${uniq()}`;
  await writePost(page, 'free', title, 'RSS 본문');

  const res = await request.get('/rss/free');
  expect(res.status(), 'RSS 200').toBe(200);
  expect(res.headers()['content-type'], 'RSS 콘텐츠 타입').toMatch(/rss\+xml|xml/);
  const xml = await res.text();
  expect(xml, '<rss> 루트').toContain('<rss');
  expect(xml, '<item> 엔트리').toContain('<item>');
  expect(xml, '방금 작성한 글 제목 포함').toContain(title);
});

// 신고 폼은 댓글 '작성자 본인'에게는 숨겨지므로(자기 댓글 신고 방지),
// 댓글은 별도 회원이 달고 관리자가 그 댓글을 신고한다(멀티 액터).
test('댓글 신고 → 관리자 신고목록에 "댓글" 유형 + 사유 노출', async ({ page, browser, baseURL }) => {
  // 관리자: 대상 글 작성
  const postUrl = await writePost(page, 'free', `E2E댓글신고글 ${uniq()}`, '댓글 신고 대상');

  // 별도 회원: 그 글에 댓글 작성
  const ctx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const member = await ctx.newPage();
  await registerUser(member);
  await member.goto(postUrl, { waitUntil: 'networkidle' });
  await member.locator('#comment-form textarea[name="content"]').fill(`신고대상댓글 ${uniq()}`);
  await Promise.all([
    member.waitForLoadState('networkidle'),
    member.locator('#comment-form button[type="submit"]').click(),
  ]);
  await ctx.close();

  // 관리자: 그 댓글을 신고 (<details> 안의 신고 폼 펼치고 제출)
  await page.goto(postUrl, { waitUntil: 'networkidle' });
  const reason = `E2E댓글신고사유 ${uniq()}`;
  const reportForm = page.locator('form[action^="/comment/"][action$="/report"]').first();
  await expect(reportForm, '타인 댓글엔 신고 폼이 보여야 함').toHaveCount(1);
  const summary = page.locator('.comment details:has(form[action$="/report"]) summary').first();
  if (await summary.count()) await summary.click();
  await reportForm.locator('input[name="reason"]').fill(reason);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    reportForm.locator('button[type="submit"]').click(),
  ]);

  // 관리자 신고 목록: 사유 노출 + 해당 행 유형이 "댓글"
  await page.goto('/admin/reports', { waitUntil: 'networkidle' });
  const row = page.locator('tr', { hasText: reason }).first();
  await expect(row, '신고 사유 행 노출').toBeVisible();
  await expect(row.getByRole('cell', { name: '댓글', exact: true }), '유형=댓글').toBeVisible();

  // 정리: 신고 기록 삭제
  const del = row.locator('form[action$="/delete"] button').first();
  if (await del.count()) {
    await Promise.all([page.waitForLoadState('networkidle'), del.click()]).catch(() => {});
  }
});
