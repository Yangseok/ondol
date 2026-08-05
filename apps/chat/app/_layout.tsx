/**
 * 앱 루트 (D-170) — 전역 제공자와 인증 가드.
 *
 * 서버 상태(React Query)와 클라이언트 상태(Zustand)를 여기서 갈라 둔다.
 */
import '../global.css';

import { useEffect } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { Stack, usePathname, useRouter, useSegments } from 'expo-router';
import { StatusBar } from 'expo-status-bar';
import { SafeAreaProvider } from 'react-native-safe-area-context';
import { View } from 'react-native';

import { hydrateSession, useSessionStore } from '../src/stores/session';
import { destinationAfterLogin, shouldRememberDestination } from '../src/data/rules';
import { headerOptions, useNavColors } from '../src/ui/theme';
import { useT } from '../src/i18n';
import { useChatRealtime } from '../src/hooks/realtime';

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // 목록·메시지는 화면을 다시 볼 때마다 새로고침되는 편이 자연스럽다.
      staleTime: 10_000,
      retry: 1,
    },
  },
});

/**
 * 로그인 전에는 (auth) 밖으로 못 나가고, 로그인 후에는 (auth) 에 머물지 않는다.
 *
 * **`hydrated` 가 끝나기 전에는 아무 곳으로도 보내지 않는다** — 저장된 세션을 복원하는
 * 중인데 `user` 가 아직 `null` 이라고 로그인 화면으로 튕기면, 복원이 끝나는 순간 다시
 * 탭으로 튕기는 화면 깜빡임이 생긴다.
 *
 * **딥링크 × 인증 게이트 (§11-7 M9 잔여, D-216)**: 비로그인 상태로 딥링크(초대 등)로
 * 들어오면 로그인 화면으로 튕기는 것까지는 맞지만, 예전엔 로그인이 끝난 뒤 무조건 `/(tabs)`
 * 로 보내 **딥링크가 가리킨 곳을 잊었다.** 튕기기 직전 경로를 `pendingRedirect`(세션 스토어,
 * 비영속)에 기억해 뒀다가 로그인 성공 시 그리로 돌아간다. 초대뿐 아니라 어떤 딥링크든 같은
 * 경로 하나로 처리된다 — 판정(`shouldRememberDestination`/`destinationAfterLogin`)은
 * `src/data/rules.ts`.
 */
function useAuthGate() {
  const user = useSessionStore((s) => s.user);
  const hydrated = useSessionStore((s) => s.hydrated);
  const pendingRedirect = useSessionStore((s) => s.pendingRedirect);
  const setPendingRedirect = useSessionStore((s) => s.setPendingRedirect);
  const segments = useSegments();
  const pathname = usePathname();
  const router = useRouter();

  useEffect(() => {
    if (!hydrated) return;
    const inAuthGroup = segments[0] === '(auth)';
    if (!user && !inAuthGroup) {
      if (shouldRememberDestination(pathname, inAuthGroup)) setPendingRedirect(pathname);
      router.replace('/(auth)/login');
    } else if (user && inAuthGroup) {
      // 딥링크 복귀 목적지는 런타임에 계산된 임의 경로라 Expo Router 의 정적 타입 라우트
      // 유니온을 만족시킬 수 없다 — 그 파라미터 타입 자체를 가져와 캐스팅한다.
      router.replace(destinationAfterLogin(pendingRedirect) as Parameters<typeof router.replace>[0]);
      setPendingRedirect(null);
    }
  }, [user, hydrated, segments, pathname, pendingRedirect, router, setPendingRedirect]);
}

function RootNavigator() {
  useAuthGate();
  useChatRealtime();
  const hydrated = useSessionStore((s) => s.hydrated);
  const t = useT();
  const c = useNavColors();
  // 복원 중에는 빈 화면(즉시 사라짐, 대부분 SecureStore 조회 한 번) — 로그인/탭 화면이
  // 잘못된 상태로 잠깐 그려졌다 바뀌는 것보다 낫다.
  if (!hydrated) return <View style={{ flex: 1, backgroundColor: c.surface }} />;
  return (
    // iOS 뒤로가기 버튼은 **이전 화면의 title** 을 라벨로 쓴다. 탭 그룹에는 title 이 없어
    // 세그먼트 이름인 "(tabs)" 가 그대로 노출된다 — 화면마다 라벨을 못박아야 한다.
    // 빠뜨리기 쉬운 자리라 **기본값을 screenOptions 에 둔다**: 새 화면을 추가하면서 잊어도
    // "(tabs)" 대신 언어에 맞는 "뒤로"가 나온다. (iOS·웹 전용 옵션 — Android 는 영향 없음)
    <Stack screenOptions={{ ...headerOptions(c), headerBackTitle: t('common.back') }}>
      <Stack.Screen name="(auth)/login" options={{ headerShown: false }} />
      <Stack.Screen name="(tabs)" options={{ headerShown: false }} />
      {/* 어디서 왔는지가 분명한 화면은 그 이름을 라벨로 준다 — "뒤로"보다 한 걸음 친절하다. */}
      <Stack.Screen name="chat/[id]/index" options={{ title: '', headerBackTitle: t('nav.back_to_list') }} />
      <Stack.Screen name="chat/[id]/info" options={{ title: '' }} />
      <Stack.Screen name="chat/new" options={{ title: t('nav.new'), headerBackTitle: t('nav.back_to_list') }} />
      <Stack.Screen
        name="chat/room-new"
        options={{ title: t('room.create.title'), headerBackTitle: t('nav.rooms') }}
      />
      <Stack.Screen
        name="chat/search"
        options={{ title: t('room.search'), headerBackTitle: t('nav.back_to_list') }}
      />
      {/* 딥링크 ondolchat://invite/{code} 의 도착지 — 앱 밖에서 바로 들어온다. */}
      <Stack.Screen
        name="invite/[code]"
        options={{ title: t('invite.preview_title'), headerBackTitle: t('common.back') }}
      />
      <Stack.Screen
        name="friends/requests"
        options={{ title: t('people.requests'), headerBackTitle: t('nav.people') }}
      />
      <Stack.Screen
        name="friends/add"
        options={{ title: t('people.add'), headerBackTitle: t('nav.people') }}
      />
      <Stack.Screen
        name="settings/blocks"
        options={{ title: t('blocks.title'), headerBackTitle: t('nav.settings') }}
      />
      <Stack.Screen
        name="settings/devices"
        options={{ title: t('devices.title'), headerBackTitle: t('nav.settings') }}
      />
      <Stack.Screen
        name="settings/withdraw"
        options={{ title: t('withdraw.title'), headerBackTitle: t('nav.settings') }}
      />
    </Stack>
  );
}

export default function RootLayout() {
  useEffect(() => {
    void hydrateSession();
  }, []);
  return (
    <QueryClientProvider client={queryClient}>
      <SafeAreaProvider>
        <StatusBar style="auto" />
        <RootNavigator />
      </SafeAreaProvider>
    </QueryClientProvider>
  );
}
