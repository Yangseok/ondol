// 헤드리스 프런트 공용 린트 설정 (D-166).
//
// 예전에는 eslint 설정도 의존성도 **전무**했다. CI 는 `pnpm -r build`(=타입체크 포함)만
// 봤으므로 타입이 맞으면 전부 통과했다 — 접근성 결함은 타입 오류가 아니라서 안 잡힌다.
// D-119 의 "접근성 100"은 그래서 **회귀 방지 없는 스냅샷 시점 값**이었다.
//
// jsx-a11y 를 error 로 두는 이유: 경고로 두면 쌓이기만 하고 아무도 안 고친다.
// 지금 10벌이 통과하는 상태이므로, 여기서 막아 두면 새 결함만 걸린다.
import js from "@eslint/js";
import tseslint from "typescript-eslint";
import react from "eslint-plugin-react";
import reactHooks from "eslint-plugin-react-hooks";
import jsxA11y from "eslint-plugin-jsx-a11y";
import next from "@next/eslint-plugin-next";
import globals from "globals";

export default tseslint.config(
  {
    ignores: [
      "**/node_modules/**",
      "**/.next/**",
      "**/out/**",
      "**/*.config.js",
      "**/*.config.cjs",
      "**/*.config.mjs",
      "**/preset.cjs",
    ],
  },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: ["**/*.{ts,tsx}"],
    languageOptions: {
      globals: { ...globals.browser, ...globals.node },
    },
    plugins: { react, "react-hooks": reactHooks, "jsx-a11y": jsxA11y, "@next/next": next },
    settings: { react: { version: "18" } },
    rules: {
      ...react.configs.recommended.rules,
      ...jsxA11y.configs.recommended.rules,
      ...reactHooks.configs.recommended.rules,
      // Next 전용 규칙 — 소스에 이미 `eslint-disable @next/next/...` 주석이 있어
      // 플러그인을 안 실으면 "규칙 없음" 오류가 난다(주석이 규칙의 존재를 전제한다).
      ...next.configs.recommended.rules,
      // App Router 전용 워크스페이스라 `pages/` 가 없다 — 이 규칙은 pages 디렉터리를 전제한다.
      "@next/next/no-html-link-for-pages": "off",
      // Next.js 는 JSX 변환이 자동이라 React 임포트가 필요 없다.
      "react/react-in-jsx-scope": "off",
      "react/prop-types": "off",
      // 서버 컴포넌트에서 흔한 패턴 — 미사용 인자는 `_` 접두사로 표시한다.
      "@typescript-eslint/no-unused-vars": [
        "error",
        { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
      ],
    },
  },
);
