/** @type {import('tailwindcss').Config} */
// 서버 렌더 테마(themes/*/src/input.css)와 같은 도구(Tailwind)를 쓴다 — 파생 사이트가
// 웹과 앱에서 같은 토큰 이름으로 색을 맞출 수 있게 (D-116/D-170).
module.exports = {
  content: ['./app/**/*.{js,jsx,ts,tsx}', './src/**/*.{js,jsx,ts,tsx}'],
  presets: [require('nativewind/preset')],
  // 'media'(기본값)로 두면 웹에서 기동 직후 크래시한다: react-native-css-interop 이
  // <head> 에 스타일시트가 꽂히는 걸 감지하자마자 내부적으로 colorScheme.set() 을
  // 부르는데, 그 함수 자체가 darkMode==='media' 면 무조건 예외를 던진다(자기 모순 —
  // "media" 모드는 수동 설정을 거부하면서, 부트스트랩 코드는 그 모드에서도 수동 설정을
  // 시도한다). 'class' 로 두면 이 내부 부트스트랩이 더 이상 안 던지고, 시스템 다크모드
  // 자동 추종도 그대로 유지된다(react-native 의 `useColorScheme()` 로 직접 감지하는
  // `src/ui/theme.ts` 와는 무관한 축이라 앱 자체 다크모드 로직에는 영향 없음).
  darkMode: 'class',
  theme: {
    extend: {
      colors: {
        // Ondol 기본 팔레트 — 파생 앱은 이 값만 바꾸면 브랜드가 바뀐다.
        brand: {
          DEFAULT: '#2563eb',
          soft: '#dbeafe',
          ink: '#1e3a8a',
        },
      },
    },
  },
  plugins: [],
};
