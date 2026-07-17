/**
 * 트랙 A 테마 공유 Tailwind 설정 (D-116).
 *
 * - preflight OFF: 테마 CSS는 코어 /static/style.css *위에* 얹힌다(D-066 로딩 순서).
 *   리셋을 다시 깔면 코어 디자인 시스템(D-051/D-063)이 깨진다.
 * - 색은 전부 코어 CSS 변수(--c-*)로 매핑: 테마 src/input.css 의 :root 토큰이
 *   유틸리티 색을 구동한다 — 트랙 B(fronts/ui/preset.cjs)와 동일한 "토큰 → 변수 → 유틸리티" 구조.
 * - content 는 빌드 스크립트(build.mjs)가 THEME 환경변수로 테마 하나를 지정한다.
 */
const theme = process.env.THEME || '*';

/** @type {import('tailwindcss').Config} */
export default {
  content: [`./${theme}/templates/**/*.html`],
  corePlugins: { preflight: false },
  theme: {
    extend: {
      colors: {
        primary: {
          DEFAULT: 'var(--c-primary)',
          dark: 'var(--c-primary-dark)',
          soft: 'var(--c-primary-soft)',
        },
        onprimary: 'var(--c-on-primary)',
        ink: 'var(--c-ink)',
        body: 'var(--c-text)',
        muted: 'var(--c-muted)',
        line: 'var(--c-border-light)',
        border: 'var(--c-border)',
        surface: {
          DEFAULT: 'var(--c-surface)',
          2: 'var(--c-surface-2)',
        },
        canvas: 'var(--c-bg)',
        danger: 'var(--c-danger)',
        coral: 'var(--c-coral)',
        blue: 'var(--c-blue)',
      },
      borderRadius: {
        card: '14px',
      },
      boxShadow: {
        card: '0 1px 2px rgba(23,23,28,.05), 0 6px 20px rgba(23,23,28,.06)',
        lift: '0 4px 10px rgba(23,23,28,.08), 0 16px 40px rgba(23,23,28,.12)',
      },
      maxWidth: {
        page: '1080px',
      },
    },
  },
};
