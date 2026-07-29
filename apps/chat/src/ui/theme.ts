/**
 * 내비게이션 색 (D-185) — **헤더·탭바는 nativewind 가 칠하지 못한다.**
 *
 * 화면 본문은 `dark:` 클래스로 다크모드를 따라가는데, expo-router 의 헤더와 탭바는
 * React Navigation 이 그리므로 클래스가 닿지 않는다. 그대로 두면 **본문만 어둡고 헤더는 흰**
 * 화면이 된다(실제로 그랬다). 색을 한 곳에서 정해 `screenOptions` 로 넘긴다.
 *
 * 값은 tailwind.config.js 의 팔레트와 같은 것을 쓴다 — 두 곳에서 색이 갈라지면 경계가 드러난다.
 */
import { useColorScheme } from 'react-native';

export interface NavColors {
  /** 헤더·탭바 배경 */
  surface: string;
  /** 제목·아이콘 기본색 */
  text: string;
  /** 보조 텍스트·비활성 아이콘 */
  muted: string;
  /** 경계선 */
  border: string;
  /** 활성 탭 */
  accent: string;
}

const LIGHT: NavColors = {
  surface: '#ffffff',
  text: '#171717',
  muted: '#6b7280',
  border: '#f5f5f5',
  accent: '#2563eb',
};

const DARK: NavColors = {
  surface: '#0a0a0a',
  text: '#fafafa',
  muted: '#9ca3af',
  border: '#262626',
  accent: '#60a5fa',
};

export function useNavColors(): NavColors {
  return useColorScheme() === 'dark' ? DARK : LIGHT;
}

/** `Stack`·`Tabs` 의 `screenOptions` 에 그대로 펼쳐 넣는 헤더 옵션. */
export function headerOptions(c: NavColors) {
  return {
    headerStyle: { backgroundColor: c.surface },
    headerTintColor: c.text,
    headerTitleStyle: { color: c.text },
    headerShadowVisible: false,
    contentStyle: { backgroundColor: c.surface },
  } as const;
}
