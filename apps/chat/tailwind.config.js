/** @type {import('tailwindcss').Config} */
// 서버 렌더 테마(themes/*/src/input.css)와 같은 도구(Tailwind)를 쓴다 — 파생 사이트가
// 웹과 앱에서 같은 토큰 이름으로 색을 맞출 수 있게 (D-116/D-170).
module.exports = {
  content: ['./app/**/*.{js,jsx,ts,tsx}', './src/**/*.{js,jsx,ts,tsx}'],
  presets: [require('nativewind/preset')],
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
