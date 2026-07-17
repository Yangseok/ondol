// Ondol 트랙 B 공유 Tailwind 프리셋 (D-111 §4).
// 색은 CSS 변수를 참조한다 — 백엔드 /api/site 디자인 토큰(--c-primary)이 :root 에 주입되면
// Tailwind 유틸리티(text-primary 등)가 자동으로 따라온다(두 트랙 색 아이덴티티 공유).
// 유형별 프런트는 globals.css 의 :root 에서 기본값만 다르게 둔다.
/** @type {import('tailwindcss').Config} */
module.exports = {
  theme: {
    extend: {
      colors: {
        primary: "var(--c-primary)",
        "primary-dark": "var(--c-primary-dark)",
        "primary-soft": "var(--c-primary-soft)",
        ink: "var(--ink)",
        muted: "var(--muted)",
        line: "var(--line)",
        paper: "var(--paper, #ffffff)",
        canvas: "var(--bg)",
        hot: "var(--hot, #e0341f)",
      },
      fontFamily: {
        sans: [
          "system-ui",
          "-apple-system",
          "Apple SD Gothic Neo",
          "Malgun Gothic",
          "sans-serif",
        ],
        serif: [
          "Iowan Old Style",
          "Apple SD Gothic Neo",
          "Georgia",
          "Nanum Myeongjo",
          "serif",
        ],
        mono: ["ui-monospace", "SFMono-Regular", "Menlo", "monospace"],
      },
      borderRadius: {
        card: "14px",
      },
      boxShadow: {
        card: "0 1px 2px rgb(16 18 24 / .05), 0 12px 28px -14px rgb(16 18 24 / .18)",
        lift: "0 4px 10px rgb(16 18 24 / .06), 0 22px 44px -18px rgb(16 18 24 / .28)",
      },
      maxWidth: {
        page: "1080px",
      },
    },
  },
};
