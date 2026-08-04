/**
 * 규칙 거울 단위 테스트 설정 (D-183).
 *
 * 대상은 `src/**` 의 순수 TS 뿐이다 — 화면(RN 컴포넌트)은 여기서 돌리지 않는다.
 * RN 을 테스트하려면 jest-expo + 렌더러가 필요한데, 지금 지켜야 하는 것은 **판정**이지
 * 렌더 결과가 아니다(화면은 사람이 보고, 규칙은 기계가 본다).
 *
 * `include` 를 명시하는 이유: 이 저장소는 모노레포라, 범위를 정하지 않으면 러너가
 * `fronts/`·`e2e/` 까지 긁어 남의 테스트로 빨간불이 난다.
 *
 * `resolve.alias` (D-209): `rules.test.ts` → `hooks/chat.ts` → `chatClient` →
 * `httpClient` → `stores/session.ts` 를 거쳐 `react-native`/`expo-secure-store` 까지
 * import 그래프가 이어진다(M9 실연결로 session.ts 가 그 둘을 쓰게 됐다). RN 소스는 Flow
 * 문법이라 Vite 가 파싱하지 못해 무관한 판정 테스트가 깨진다 — Metro 는 이 설정을 보지
 * 않으므로 실제 앱 번들은 그대로다.
 * `expo-image-manipulator` 도 같은 이유로 추가됐다(D-212, HEIC 정규화) — 그 패키지가
 * `expo-modules-core` 를 끌어오는데 `__DEV__` 전역이 Node 환경에 없어 임포트 자체가 깨진다.
 */
import { defineConfig } from 'vitest/config';
import path from 'node:path';

export default defineConfig({
  test: {
    root: __dirname,
    include: ['src/**/*.test.ts'],
    environment: 'node',
  },
  resolve: {
    alias: {
      'react-native': path.resolve(__dirname, 'src/test-stubs/react-native.ts'),
      'expo-secure-store': path.resolve(__dirname, 'src/test-stubs/expo-secure-store.ts'),
      'expo-image-manipulator': path.resolve(__dirname, 'src/test-stubs/expo-image-manipulator.ts'),
      'expo-file-system': path.resolve(__dirname, 'src/test-stubs/expo-file-system.ts'),
    },
  },
});
