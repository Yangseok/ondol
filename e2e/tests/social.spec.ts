import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { ensureSocialAi, clearSocialAi, ensureSocialChannel, uniq } from '../helpers';

/**
 * SNS 마케팅 (D-253) — **브라우저 JS 가 있어야만 검증되는 것**만 다룬다.
 *
 * 나머지(권한 경계·자격증명 암호화·큐 적재·워커 상태 전이)는 Rust 통합 테스트가 이미 지킨다.
 * 여기 있는 이유는 하나다: AI 3안 채택은 **순수 프런트 동작**이라 서버 테스트가 닿지 못한다.
 * 그 경로가 깨지면 글은 멀쩡히 발행되고 `origin` 만 조용히 `manual` 로 남아,
 * 몇 달 뒤 "AI 초안이 성과가 좋은가"를 물을 때 데이터가 전부 비어 있는 것을 발견하게 된다.
 */
test.describe('SNS 마케팅 — AI 초안', () => {
  test.use({ storageState: ADMIN_STATE });

  test('배정이 없으면 생성 버튼 대신 안내가 뜬다', async ({ page }) => {
    await clearSocialAi(page);
    await page.goto('/admin/social/new', { waitUntil: 'networkidle' });

    // 블록 자체는 있어야 한다 — 통째로 숨기면 "지정했는데 왜 안 보이나"가 조용한 실패가 된다.
    await expect(page.locator('#social-ai')).toBeVisible();
    // 생성 입력창은 없고, 배정 화면으로 가는 길이 보여야 한다.
    await expect(page.locator('#ai-topic')).toHaveCount(0);
    await expect(page.locator('#social-ai a[href="/admin/ai"]')).toBeVisible();
  });

  test('3안 생성 → 채택하면 본문이 채워지고 origin 이 ai_edited 로 저장된다', async ({ page }) => {
    await ensureSocialAi(page);
    await ensureSocialChannel(page);
    await page.goto('/admin/social/new', { waitUntil: 'networkidle' });

    await expect(page.locator('#ai-topic')).toBeVisible();
    // 실제 모델은 죽은 주소라 응답하지 않는다. 여기서 확인하는 것은
    // "버튼이 요청을 쏘고 결과 영역이 응답으로 바뀌는가" 까지다.
    const go = page.locator('[data-ai=""]');
    await go.click();
    // 누르자마자 "만드는 중" 문구가 들어간다 — 그것이 응답으로 바뀔 때까지 기다린다.
    // 아니면 늦게 온 응답이 아래에서 심은 카드를 지운다.
    await expect(page.locator('#social-ai-out')).not.toContainText((await go.getAttribute('data-loading'))!);
    await expect(page.locator('#social-ai-out')).not.toBeEmpty();

    // 채택 흐름은 서버 응답과 무관하게 검증할 수 있어야 한다 —
    // 3안 카드를 직접 심어 "이 안 쓰기" 클릭 → 본문/origin 반영을 본다.
    const picked = `AI가 뽑은 문구 ${uniq()}`;
    await page.locator('#social-ai-out').evaluate((el, text) => {
      el.innerHTML =
        '<div class="social-var"><button type="button" class="btn btn-sm social-pick" ' +
        `data-text="${text}">이 안 쓰기</button></div>`;
    }, picked);

    await page.locator('.social-pick').click();
    await expect(page.locator('#s-body')).toHaveValue(picked);
    // 출처 표시가 바뀌어야 나중에 성과를 가를 수 있다(§12-4).
    await expect(page.locator('#s-origin')).toHaveValue('ai_edited');

    // 실제로 저장까지 가서 그 값이 살아남는지 본다 — hidden 필드가 폼에 실려야 의미가 있다.
    await page.locator('input[name="link_url"]').fill('https://example.com/e2e');
    await Promise.all([
      page.waitForURL(/\/admin\/social\/\d+$/),
      page.locator('form.form button[type="submit"]').click(),
    ]);
    // 같은 문구가 상세 본문과 채널별 미리보기에 함께 나오므로 **본문 카드**로 좁힌다.
    await expect(page.locator('.social-body-card')).toContainText(picked);
  });
});

/**
 * 월간 캘린더 (D-253) — 주간과 **같은 요일 열**을 쓰는지 눈으로 확인한다.
 * 서버 렌더라 통합 테스트도 보지만, 뷰 전환은 사용자가 클릭으로 오가는 경로라 여기서도 본다.
 */
test.describe('SNS 마케팅 — 캘린더 뷰 전환', () => {
  test.use({ storageState: ADMIN_STATE });

  test('주간 ↔ 월간 전환이 되고 요일 열이 어긋나지 않는다', async ({ page }) => {
    await page.goto('/admin/social', { waitUntil: 'networkidle' });
    const weekHeads = await page.locator('.social-wh').allTextContents();
    expect(weekHeads).toHaveLength(7);

    // 캘린더 칸의 글 제목에도 '주간/월간'이 들어갈 수 있으므로 **툴바 안에서** 고른다.
    const toolbar = page.locator('.admin-search').first();
    await toolbar.getByRole('link', { name: '월간', exact: true }).click();
    await page.waitForLoadState('networkidle');
    await expect(page.locator('.social-cal.is-month')).toBeVisible();

    const monthHeads = await page.locator('.social-wh').allTextContents();
    // 열이 어긋나면 사용자가 요일을 잘못 읽는다.
    expect(monthHeads).toEqual(weekHeads);
    // 월간 격자는 늘 주 단위로 채워진다(35 또는 42칸).
    const cells = await page.locator('.social-day').count();
    expect(cells % 7).toBe(0);

    await toolbar.getByRole('link', { name: '주간', exact: true }).click();
    await page.waitForLoadState('networkidle');
    await expect(page.locator('.social-cal.is-month')).toHaveCount(0);
    expect(await page.locator('.social-day').count()).toBe(7);
  });
});
