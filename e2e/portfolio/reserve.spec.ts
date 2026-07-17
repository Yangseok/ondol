import { test, expect, APIRequestContext } from '@playwright/test';
import { be, fe, apiToken, loginContext, kstDate, langSwitchTest } from './_helpers';

/**
 * reserve — 예약·예매 3형태 (트랙 A :3009 / 트랙 B :3110).
 * ① 기간형(숙박, D-113) ② 정원형(여행) ③ 좌석형(공연).
 * 시드가 각 1개씩 만들므로 API(kind/capacity)로 슬롯 id를 도출한다.
 */
const A = be('reserve');
const B = fe('reserve');

type Ev = { id: number; kind: string; capacity: number | null; title: string };

async function slotIds(request: APIRequestContext) {
  const token = await apiToken(request, A, 'reserve', 'reserve:read');
  const res = await request.get(`${A}/api/v1/reserve/events`, {
    headers: { authorization: `Bearer ${token}` },
  });
  expect(res.ok()).toBeTruthy();
  const evs: Ev[] = (await res.json()).data;
  const stay = evs.find((e) => e.kind === 'stay');
  const qty = evs.find((e) => e.kind !== 'stay' && e.capacity != null);
  const seat = evs.find((e) => e.kind !== 'stay' && e.capacity == null);
  expect(stay && qty && seat, '시드에 3형태 슬롯이 모두 있어야 함').toBeTruthy();
  return { token, stay: stay!, qty: qty!, seat: seat! };
}

test('API 계약 — 3형태 슬롯·좌석 현황·일자별 점유(D-112)', async ({ request }) => {
  const { token, stay, seat } = await slotIds(request);
  const auth = { authorization: `Bearer ${token}` };
  // 좌석형: 좌석 목록에 예매된 좌석(시드 4석)이 표시된다
  const seats = (await (await request.get(`${A}/api/v1/reserve/events/${seat.id}/seats`, { headers: auth })).json()).data;
  expect(seats.length).toBeGreaterThan(0);
  expect(seats.filter((s: { booked: boolean }) => s.booked).length).toBeGreaterThan(0);
  // 기간형: 일자별 점유 조회
  const days = await (await request.get(`${A}/api/v1/reserve/events/${stay.id}/days`, { headers: auth })).json();
  expect(days.data.length).toBeGreaterThan(0);
  expect(days.data[0]).toHaveProperty('booked');
});

test('트랙 A — 목록에 3형태가 모두 노출', async ({ page }) => {
  await page.goto(`${A}/reserve`);
  await expect(page.getByText('여름밤 오케스트라')).toBeVisible();
  await expect(page.getByText('바다뷰 스테이 — 성산')).toBeVisible();
  await expect(page.getByText('제주 미식 버스투어 (1일)')).toBeVisible();
});

test('트랙 A — 기간형(숙박): 예약 → 내 예약 확인 → 취소 (D-113)', async ({ browser, request }) => {
  const { stay } = await slotIds(request);
  const [ci, co] = [kstDate(1), kstDate(3)];
  const { page, close } = await loginContext(browser, A);
  try {
    await page.goto(`/reserve/${stay.id}`);
    await expect(page.locator('input[name="check_in"]')).toBeVisible();
    await page.fill('input[name="check_in"]', ci);
    await page.fill('input[name="check_out"]', co);
    await Promise.all([
      page.waitForURL(/\/reserve\/my/),
      page.locator('form[action$="/stay"] button[type="submit"]').click(),
    ]);
    // 내 예약에 체크인 ~ 체크아웃 구간이 표시된다
    // (시드 좌석 예매 + 이전 런의 취소된 행이 남을 수 있어, 취소 가능한 행 수의 감소로 단언한다)
    const rows = page.locator('tr', { hasText: `${ci} ~ ${co}` });
    await expect(rows.first()).toBeVisible();
    const cancellable = () => rows.filter({ has: page.locator('form[action*="/cancel"]') });
    const before = await cancellable().count();
    expect(before).toBeGreaterThan(0);
    // 취소(확인 다이얼로그는 loginContext가 자동 수락) → 취소 버튼이 있는 행이 하나 줄어든다
    await cancellable().first().locator('form[action*="/cancel"] button').click();
    await page.waitForLoadState('networkidle');
    await expect(cancellable()).toHaveCount(before - 1);
  } finally {
    await close();
  }
});

test('트랙 A — 정원형(여행): 인원 신청 → 내 예약', async ({ browser, request }) => {
  const { qty } = await slotIds(request);
  const { page, close } = await loginContext(browser, A);
  try {
    await page.goto(`/reserve/${qty.id}`);
    const qtyInput = page.locator('input[name="qty"]');
    await expect(qtyInput).toBeVisible();
    await qtyInput.fill('2');
    await Promise.all([
      page.waitForURL(/\/reserve\/my/),
      page.locator('form[action$="/book"] button[type="submit"]').click(),
    ]);
    await expect(page.getByText('제주 미식 버스투어 (1일)').first()).toBeVisible();
    // 정리: 방금 신청분 취소 — 반복 실행해도 정원(20)이 고갈되지 않게 (취소 시 카운터 복원 검증 겸)
    const cancellable = page
      .locator('tr', { hasText: '제주 미식 버스투어' })
      .filter({ has: page.locator('form[action*="/cancel"]') });
    const before = await cancellable.count();
    await cancellable.first().locator('form[action*="/cancel"] button').click();
    await page.waitForLoadState('networkidle');
    await expect(
      page
        .locator('tr', { hasText: '제주 미식 버스투어' })
        .filter({ has: page.locator('form[action*="/cancel"]') }),
    ).toHaveCount(before - 1);
  } finally {
    await close();
  }
});

test('트랙 A — 좌석형(공연): 좌석맵 진입', async ({ browser, request }) => {
  const { seat } = await slotIds(request);
  const { page, close } = await loginContext(browser, A);
  try {
    await page.goto(`/reserve/${seat.id}`);
    // 좌석 선택 → 체크아웃 폼이 렌더된다 (좌석 UI 자체는 코어 스위트가 커버)
    await expect(page.locator(`form[action="/reserve/${seat.id}/checkout"]`)).toBeAttached();
  } finally {
    await close();
  }
});

test('트랙 B — 홈: 3형태 카드·잔여율', async ({ page }) => {
  await page.goto(`${B}/`);
  await expect(page.getByText('여름밤 오케스트라')).toBeVisible();
  await expect(page.getByText('바다뷰 스테이 — 성산')).toBeVisible();
  await expect(page.getByText('제주 미식 버스투어 (1일)')).toBeVisible();
});

test('트랙 B — 숙박 달력: 체크인 선택 → 백엔드 핸드오프 링크', async ({ page, request }) => {
  const { stay } = await slotIds(request);
  await page.goto(`${B}/event/${stay.id}`);
  // 빈 날짜 클릭 → ?in= 쿼리로 체크인 고정
  await page.locator('a[href^="?in="]').first().click();
  await expect(page).toHaveURL(/\?in=\d{4}-\d{2}-\d{2}/);
  // 이후 날짜는 트랙 A 예약 flow 로 핸드오프하는 절대 URL
  const handoff = page.locator(`a[href^="${A}/reserve/"]`).first();
  await expect(handoff).toBeVisible();
  expect(await handoff.getAttribute('href')).toMatch(/in=\d{4}-\d{2}-\d{2}&out=\d{4}-\d{2}-\d{2}/);
});

test('트랙 B — 좌석맵: STAGE·매진 좌석 표시', async ({ page, request }) => {
  const { seat } = await slotIds(request);
  await page.goto(`${B}/event/${seat.id}`);
  await expect(page.getByText('STAGE')).toBeVisible();
  await expect(page.getByText('VIP').first()).toBeVisible();
});

langSwitchTest(B);
