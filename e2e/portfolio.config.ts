import { defineConfig, devices } from '@playwright/test';

/**
 * 파생 포트폴리오 20벌 E2E 설정 (D-111 4순위 · D-067 확장).
 *
 * 코어 스위트(playwright.config.ts)와 달리 서버 자동 기동을 하지 않는다 —
 * 20개 서버(백엔드 10 + Next 프런트 10)는 scripts/portfolio-e2e.sh 가 오케스트레이션한다.
 *
 *   scripts/portfolio-e2e.sh test          # up → 이 스위트 → down (원샷)
 *   scripts/portfolio-e2e.sh up            # 개발 중엔 띄워두고
 *   npx playwright test -c portfolio.config.ts [--grep reserve]
 *
 * 각 spec 파일 = 사이트 유형 1종(트랙 A + 트랙 B). 사이트별 DB가 분리돼 있어
 * 파일 단위 병렬은 안전하지만, next dev 첫 컴파일 부하를 고려해 워커는 4로 제한.
 */
export default defineConfig({
  testDir: './portfolio',
  fullyParallel: false, // 파일 내부는 순차(쓰기 플로우 순서 보장), 파일 간은 워커로 병렬
  workers: 4,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: [['list'], ['html', { open: 'never', outputFolder: 'playwright-report-portfolio' }]],
  timeout: 60_000, // next dev 첫 요청 컴파일(수 초~수십 초)을 흡수
  expect: { timeout: 10_000 },
  use: {
    actionTimeout: 15_000,
    navigationTimeout: 45_000,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    locale: 'ko-KR',
  },
  projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }],
});
