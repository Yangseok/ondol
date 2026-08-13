import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

/**
 * 운영자 입력 이름의 다국어 (D-244).
 *
 * 예전에는 화면이 반쪽이었다 — EN 으로 바꾸면 섹션 제목("Community")만 영어가 되고
 * 메뉴와 게시판 이름은 한국어로 남았다. 그 둘의 출처가 달랐기 때문이다:
 * 앞은 i18n 카탈로그, 뒤는 DB 에 저장된 운영자 입력.
 *
 * 지금은 번역 테이블이 그 간극을 메운다. 검사는 둘이다 —
 * **시드 항목은 3언어를 따라가고**, **번역하지 않은 항목은 원본이 그대로 남는다.**
 */

test.describe('언어 전환 — 메뉴와 게시판 이름도 따라간다', () => {
  test('시드 메뉴·게시판이 ko/en/ja 로 바뀐다', async ({ page }) => {
    const seen: Record<string, string> = {};
    for (const lang of ['ko', 'en', 'ja']) {
      await page.goto(`/lang/${lang}`, { waitUntil: 'networkidle' });
      await page.goto('/', { waitUntil: 'networkidle' });
      seen[lang] = await page.locator('.main-menu').innerText();
    }
    // 세 언어의 메뉴 문자열이 서로 달라야 한다 — 하나라도 같으면 번역이 안 걸린 것이다
    expect(seen.ko).not.toBe(seen.en);
    expect(seen.en).not.toBe(seen.ja);
    expect(seen.ko).not.toBe(seen.ja);

    // 대표 문구로 확인 (카탈로그 seed.menu.* 값)
    expect(seen.ko).toContain('커뮤니티');
    expect(seen.en).toContain('Community');
    expect(seen.ja).toContain('コミュニティ');

    // 게시판 이름(홈 칩 줄)도 같이 움직인다 — 예전에는 여기만 한국어로 남았다
    await page.goto('/lang/en', { waitUntil: 'networkidle' });
    await page.goto('/', { waitUntil: 'networkidle' });
    const chips = await page.locator('.chip-row').innerText();
    expect(chips).toContain('Free board');
    expect(chips).not.toContain('자유게시판');
  });

  test('카테고리는 이름표만 번역되고 필터는 그대로 동작한다', async ({ page }) => {
    // 저장값(?cat=)까지 번역하면 `posts.category` 와 어긋나 아무것도 안 걸린다.
    await page.goto('/lang/en', { waitUntil: 'networkidle' });
    await page.goto('/board/free', { waitUntil: 'networkidle' });
    const chip = page.locator('.cat-tabs a', { hasText: 'Chat' }).first();
    await expect(chip, 'EN 에서 카테고리 이름표가 번역돼야 한다').toBeVisible();

    const href = await chip.getAttribute('href');
    expect(href, '링크의 cat 값은 원본이어야 한다').toContain(encodeURIComponent('잡담'));

    await chip.click();
    await page.waitForLoadState('networkidle');
    // 필터가 실제로 걸렸는지 — 결과가 비어 있지 않아야 한다
    await expect(page.locator('.list-table tbody tr, .empty').first()).toBeVisible();
    expect(await page.locator('.empty').count(), '필터가 아무것도 못 찾았다').toBe(0);
  });
});

test.describe('관리 화면에서 번역을 넣는다', () => {
  test.use({ storageState: ADMIN_STATE });

  test('운영자가 만든 메뉴도 언어별 이름을 가진다', async ({ page }) => {
    const ko = `E2E메뉴${uniq()}`;
    const en = `E2EMenu${uniq()}`;

    await page.goto('/admin/menus', { waitUntil: 'networkidle' });
    const form = page.locator('form[action="/admin/menus"]').last();
    await form.locator('input[name="title"]').fill(ko);
    await form.locator('input[name="t_en"]').fill(en);
    await form.locator('input[name="url"]').fill('/board/free');
    await Promise.all([page.waitForLoadState('networkidle'), form.locator('button[type="submit"]').click()]);

    await page.goto('/lang/ko', { waitUntil: 'networkidle' });
    await page.goto('/', { waitUntil: 'networkidle' });
    await expect(page.locator('.main-menu')).toContainText(ko);

    await page.goto('/lang/en', { waitUntil: 'networkidle' });
    await page.goto('/', { waitUntil: 'networkidle' });
    await expect(page.locator('.main-menu'), 'EN 번역이 안 걸렸다').toContainText(en);

    // 번역하지 않은 JA 는 원본이 그대로 — 이름이 사라지면 안 된다
    await page.goto('/lang/ja', { waitUntil: 'networkidle' });
    await page.goto('/', { waitUntil: 'networkidle' });
    await expect(page.locator('.main-menu'), 'JA 는 원본으로 폴백해야 한다').toContainText(ko);

    // 정리 — **행은 텍스트가 아니라 입력값으로 찾는다.**
    //
    // `locator('tr', { hasText: ko })` 로 잡았다가 커뮤니티 메뉴를 통째로 날렸다.
    // 메뉴 목록의 각 행에는 상위 메뉴 `<select>` 가 있고 그 `<option>` 들이 **최상위 메뉴 제목을
    // 텍스트로** 담고 있다. 방금 만든 메뉴도 최상위라 모든 옵션 목록에 들어가고, 그래서
    // `hasText` 가 **모든 행**에 맞았다. `.first()` 는 첫 행(커뮤니티)이었고,
    // `menus.parent_id` 가 CASCADE 라 자식 넷까지 함께 사라졌다.
    page.on('dialog', (d) => d.accept());
    await page.goto('/lang/ko', { waitUntil: 'networkidle' });
    await page.goto('/admin/menus', { waitUntil: 'networkidle' });
    const del = page.locator(
      `tr:has(input[name="title"][value="${ko}"]) form[action$="/delete"] button[type="submit"]`,
    );
    await expect(del, '정리할 행을 못 찾았다 — 남으면 다음 실행이 오염된다').toHaveCount(1);
    await Promise.all([page.waitForLoadState('networkidle'), del.click()]);
    await expect(page.locator(`input[name="title"][value="${ko}"]`)).toHaveCount(0);
  });
});
