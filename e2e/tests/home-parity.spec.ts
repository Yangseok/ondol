import { test, expect, type Page } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

/**
 * 홈 패리티 (D-237/D-238) — `docs/main-renewal/preview.html` 은 참고 그림이 아니라 **명세**다.
 *
 * 이 스위트가 없으면 미리보기와 실제는 조용히 갈라진다. 실제로 미리보기 CSS 가 통째로
 * 깨져 있는데 아무 오류도 콘솔 경고도 없이 "왜 밋밋하지"로만 보였던 사고가 있었다
 * (주석 안의 별표+슬래시가 `:root` 를 날렸다 — 01-design-system.md §5).
 * 그래서 눈이 아니라 브라우저에 묻는다.
 *
 * 대표 문자열은 **미리보기 파일에서 직접 읽는다.** 테스트에 상수로 박아 두면 미리보기를
 * 고치고 이 파일을 안 고쳤을 때 통과해 버린다 — 그러면 명세가 아니라 사본이 하나 더 느는 것뿐이다.
 *
 * 날짜는 검사하지 않는다. 시드가 상대값(`days_ago`)이라 실행일마다 달라지는 것이 정상이다(05 §2).
 */

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const PREVIEW = pathToFileURL(path.resolve(__dirname, '../../docs/main-renewal/preview.html')).href;

/** 미리보기에서 대표 문자열을 뽑는다 — 이 셀렉터들이 곧 "무엇이 같아야 하는가"의 정의다. */
async function previewStrings(page: Page) {
  await page.goto(PREVIEW);
  return page.evaluate(() => {
    const txt = (sel: string) => document.querySelector(sel)?.textContent?.trim() ?? '';
    return {
      cover: txt('.cover-title'),
      hot: txt('.row-list .row .row-title'),
      // ④ 좌측(스토어)의 첫 카드, ⑤ 좌측(위키)의 첫 행
      product: txt('.duo.wide-left section:first-child .card-title'),
      wiki: txt('.duo.even section:first-child .row-title'),
      gallery: txt('.card-cap'),
    };
  });
}

test.describe('홈 — 미리보기와 어긋나지 않는다', () => {
  test('디자인 토큰이 살아 있다', async ({ page }) => {
    await page.goto('/', { waitUntil: 'networkidle' });
    const tokens = await page.evaluate(() => {
      const cs = getComputedStyle(document.documentElement);
      return ['--c-ink', '--c-accent', '--font-serif', '--ratio-card', '--section-gap'].map(
        (n) => [n, cs.getPropertyValue(n).trim()] as const,
      );
    });
    for (const [name, value] of tokens) {
      // 빈 문자열이면 :root 블록이 통째로 날아간 것이다 — 레이아웃은 멀쩡해 보인다
      expect(value, `${name} 이 비어 있다 — CSS :root 가 깨졌을 수 있다`).not.toBe('');
    }
  });

  test('승격 컴포넌트가 전부 렌더된다', async ({ page }) => {
    await page.goto('/', { waitUntil: 'networkidle' });
    for (const sel of [
      '.hero-split',
      '.cover',
      '.hot',
      '.section-head',
      '.chip-row',
      '.row-list',
      '.read-list',
      '.card-grid',
      '.banner-strip',
    ]) {
      expect(await page.locator(sel).count(), `${sel} 이 하나도 없다`).toBeGreaterThan(0);
    }
    // 6블록이 전부 살아 있다 — 빈 섹션이면 아예 안 그려지므로 개수가 곧 검사다
    expect(await page.locator('main section, main .duo section').count()).toBeGreaterThanOrEqual(6);
  });

  test('미리보기의 대표 문자열이 실제 홈에도 있다', async ({ page }) => {
    const want = await previewStrings(page);
    await page.goto('/', { waitUntil: 'networkidle' });
    const body = await page.locator('main').innerText();
    for (const [where, text] of Object.entries(want)) {
      expect(text, `미리보기에서 ${where} 문자열을 못 읽었다`).not.toBe('');
      // 미리보기의 큰따옴표는 시드 TOML 에서 이스케이프돼 들어오므로 앞뒤 따옴표는 떼고 비교
      const needle = text.replace(/^["“]|["”]$/g, '');
      expect(body, `홈에 ${where} 가 없다: ${needle}`).toContain(needle);
    }
  });

  test('제목 굵기 700 이 합성이 아니라 실제 폰트다', async ({ page }) => {
    await page.goto('/', { waitUntil: 'networkidle' });
    const weight = await page
      .locator('.section-title')
      .first()
      .evaluate((el) => getComputedStyle(el).fontWeight);
    expect(weight).toBe('700');
    // base.html 이 700 을 안 불러오면 브라우저가 가짜 볼드를 합성한다 — 획이 뭉개진다
    const href = await page.evaluate(
      () =>
        [...document.querySelectorAll('link[rel="stylesheet"]')]
          .map((l) => (l as HTMLLinkElement).href)
          .find((h) => h.includes('fonts.googleapis.com')) ?? '',
    );
    expect(href, '구글 폰트 링크를 못 찾았다').not.toBe('');
    expect(href, '폰트 URL 에 700 이 없다').toContain('700');
  });

  test('좁은 화면에서 햄버거가 나오고 메뉴가 펼쳐진다', async ({ page }) => {
    await page.setViewportSize({ width: 900, height: 900 });
    await page.goto('/', { waitUntil: 'networkidle' });
    const burger = page.locator('.nav-burger');
    await expect(burger).toBeVisible();
    await expect(page.locator('.main-menu')).toBeHidden();
    await burger.click();
    await expect(page.locator('.main-menu')).toBeVisible();
    // 2뎁스는 아코디언이 아니라 펼친 채로 보인다 (모바일엔 hover 가 없다)
    await expect(page.locator('.main-menu .submenu a').first()).toBeVisible();
  });

  test('어느 너비에서도 가로로 스크롤되지 않는다', async ({ page }) => {
    // 그리드 칸의 기본 최소폭은 `auto` 라, 제목 한 줄이 길면 칸이 부풀어 페이지 전체가
    // 가로로 밀린다. 화면을 줄여 보지 않으면 데스크톱에서는 전혀 보이지 않는 종류의 사고다.
    for (const width of [1200, 940, 900, 760, 480, 380]) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/', { waitUntil: 'networkidle' });
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - window.innerWidth,
      );
      expect(overflow, `${width}px 에서 ${overflow}px 만큼 가로로 넘친다`).toBeLessThanOrEqual(0);
    }
  });

  test('좁은 화면 패널 — 구분선은 묶음당 하나, 버튼은 한 줄', async ({ page }) => {
    // 코어의 `@media (max-width: 720px)` 블록은 `.main-menu a, .account-nav a` 에
    // `border-bottom` 과 `padding: 12px 4px` 를 준다(0,1,1). 테마가 **선언하지 않은 속성**으로
    // 새어 들어오는 종류라, 720px 아래에서만 묶음마다 줄이 두 개씩 그어지고 회원가입 알약이
    // 두 줄로 접혔다. 940~761 에서는 멀쩡해서 화면을 조금만 줄여 보면 안 보인다.
    for (const width of [720, 560, 420]) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/', { waitUntil: 'networkidle' });
      await page.locator('.nav-burger').click();
      await page.waitForTimeout(300);

      const ruled = await page.evaluate(() =>
        [...document.querySelectorAll('.main-menu .menu-item, .main-menu .has-sub')].filter(
          (e) => getComputedStyle(e).borderBottomWidth !== '0px',
        ).length,
      );
      const groups = await page.locator('.main-menu > .has-sub, .main-menu > .menu-item').count();
      expect(ruled, `${width}px 에서 구분선이 ${ruled}개 — 묶음 ${groups}개보다 많다`).toBe(groups);

      const btn = page.locator('.account-nav .btn').first();
      if (await btn.count()) {
        const h = await btn.evaluate((el) => Math.round(el.getBoundingClientRect().height));
        expect(h, `${width}px 에서 회원가입 버튼이 ${h}px — 두 줄로 접혔다`).toBeLessThan(36);
      }
    }
  });

  test('깨진 사진이 없다', async ({ page }) => {
    await page.goto('/', { waitUntil: 'networkidle' });
    const broken = await page.evaluate(() =>
      [...document.images].filter((i) => i.complete && i.naturalWidth === 0).map((i) => i.src),
    );
    expect(broken, `깨진 이미지: ${broken.join(', ')}`).toHaveLength(0);
    expect(await page.locator('main img').count()).toBeGreaterThanOrEqual(3);
  });
});

/**
 * 링크 검사는 **로그인 상태로** 한다.
 *
 * 시드 메뉴에 `/reserve/mine` 을 넣었는데 실제 라우트는 `/reserve/my` 였다. 그런데 비로그인으로
 * 두 주소를 열면 **둘 다 303 → /login** 이다 — 인증 게이트가 경로 파싱보다 먼저 돌기 때문이다.
 * 로그인해야 `/reserve/my`=200, `/reserve/mine`=400 으로 갈린다. 상태 코드만 보고 "살아 있다"고
 * 판단하면 이 종류는 영원히 안 잡힌다.
 */
test.describe('링크 — 눌러야 알 수 있는 것', () => {
  test.use({ storageState: ADMIN_STATE });

  test('헤더 메뉴와 홈의 내부 링크가 전부 살아 있다', async ({ page }) => {
    await page.goto('/', { waitUntil: 'networkidle' });
    const links: string[] = await page.evaluate(() =>
      [...document.querySelectorAll('.main-menu a, main a')]
        .map((a) => (a as HTMLAnchorElement).getAttribute('href') ?? '')
        .filter((h) => h.startsWith('/') && !h.startsWith('//') && !h.startsWith('/logout')),
    );
    const unique = [...new Set(links)];
    expect(unique.length, '링크를 못 찾았다 — 홈이 안 그려졌을 수 있다').toBeGreaterThan(10);

    const dead: string[] = [];
    for (const href of unique) {
      const res = await page.request.get(href);
      if (res.status() >= 400) dead.push(`${href} → ${res.status()}`);
    }
    expect(dead, `죽은 링크:\n${dead.join('\n')}`).toHaveLength(0);
  });

  test('계정 영역이 어느 폭에서도 한 줄이다', async ({ page }) => {
    // 로그인하면 계정 항목이 7개로 늘어 자연 폭이 460px 을 넘는다. 그때 flex 가 이 칸을
    // 줄이면 **한글은 아무 데서나 줄바꿈된다** — "알림"이 "알"/"림" 으로 세로로 쌓였다.
    // 폭이 14px, 높이가 43px 인 링크였는데 화면을 크게 쓰면 눈에 잘 안 띈다.
    for (const width of [1600, 1280, 1160, 1101, 1100, 900, 500]) {
      await page.setViewportSize({ width, height: 800 });
      await page.goto('/', { waitUntil: 'networkidle' });
      const wrapped = await page.evaluate(() =>
        [...document.querySelectorAll('.account-nav > *')]
          .filter((e) => e.getBoundingClientRect().height > 32)
          .map((e) => `${(e.textContent || '').trim().slice(0, 8)}=${Math.round(e.getBoundingClientRect().height)}px`),
      );
      expect(wrapped, `${width}px 에서 계정 항목이 여러 줄로 접혔다`).toHaveLength(0);
      // 헤더 자체도 62px 한 줄을 유지해야 한다 — 계정이 넘치면 여기가 먼저 부푼다
      const header = await page
        .locator('.header-inner')
        .evaluate((el) => Math.round(el.getBoundingClientRect().height));
      expect(header, `${width}px 에서 헤더가 ${header}px 로 부풀었다`).toBeLessThanOrEqual(62);
    }
  });

  test('좁은 화면에서도 로그아웃할 수 있다', async ({ page }) => {
    // 계정이 찌그러지는 것을 막으려고 ≤760 에서 `> a:not(.btn)` 을 숨겼던 적이 있는데,
    // 그러면 로그인 상태에서 알림·쪽지·닉네임·관리자·**로그아웃까지 전부** 사라졌다.
    // 지금은 바에서 빼는 대신 햄버거 패널 안으로 옮긴다 — 숨기는 것과 옮기는 것은 다르다.
    for (const width of [720, 560, 420]) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/', { waitUntil: 'networkidle' });
      await page.locator('.nav-burger').click();
      await page.waitForTimeout(300);
      await expect(
        page.locator('.account-nav a[href="/logout"]'),
        `${width}px 에서 로그아웃 링크가 안 보인다`,
      ).toBeVisible();
      await expect(page.locator('.account-nav .nick')).toBeVisible();
    }
  });
});
