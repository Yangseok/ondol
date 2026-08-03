/**
 * vitest 전용 스텁 (D-209) — 실제 앱 번들에는 들어가지 않는다(Metro만 씀, vitest.config.ts
 * 의 alias로만 연결된다).
 *
 * `rules.test.ts`가 지키는 것은 순수 판정 함수뿐인데, `hooks/chat.ts`(같은 파일에 있는
 * `displayTitle`/`displayAvatar`)를 통해 `chatClient` → `httpClient` → `stores/session.ts`
 * 를 거쳐 `react-native`까지 import 그래프가 이어진다. vitest 는 Metro 가 아니라 Vite 위에서
 * 도는데, RN 소스는 Flow 문법이라 Vite 가 파싱하지 못한다 — 판정 함수 테스트가 무관한 이유로
 * 깨지지 않도록 이 자리에서 끊는다.
 */
export const Platform = { OS: 'ios' as const, select: <T,>(o: { ios?: T; default?: T }) => o.ios ?? o.default };
