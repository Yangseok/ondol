/**
 * 규칙 거울 단위 테스트 설정 (D-183).
 *
 * 대상은 `src/**` 의 순수 TS 뿐이다 — 화면(RN 컴포넌트)은 여기서 돌리지 않는다.
 * RN 을 테스트하려면 jest-expo + 렌더러가 필요한데, 지금 지켜야 하는 것은 **판정**이지
 * 렌더 결과가 아니다(화면은 사람이 보고, 규칙은 기계가 본다).
 *
 * `include` 를 명시하는 이유: 이 저장소는 모노레포라, 범위를 정하지 않으면 러너가
 * `fronts/`·`e2e/` 까지 긁어 남의 테스트로 빨간불이 난다.
 */
import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    root: __dirname,
    include: ['src/**/*.test.ts'],
    environment: 'node',
  },
});
