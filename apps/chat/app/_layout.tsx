/**
 * 앱 루트 (D-170) — 전역 제공자와 인증 가드.
 *
 * 서버 상태(React Query)와 클라이언트 상태(Zustand)를 여기서 갈라 둔다.
 */
import '../global.css';

import { useEffect } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { Stack, useRouter, useSegments } from 'expo-router';
import { StatusBar } from 'expo-status-bar';
import { SafeAreaProvider } from 'react-native-safe-area-context';

import { useSessionStore } from '../src/stores/session';
import { headerOptions, useNavColors } from '../src/ui/theme';
import { useT } from '../src/i18n';

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // 목록·메시지는 화면을 다시 볼 때마다 새로고침되는 편이 자연스럽다.
      staleTime: 10_000,
      retry: 1,
    },
  },
});

/** 로그인 전에는 (auth) 밖으로 못 나가고, 로그인 후에는 (auth) 에 머물지 않는다. */
function useAuthGate() {
  const user = useSessionStore((s) => s.user);
  const segments = useSegments();
  const router = useRouter();

  useEffect(() => {
    const inAuthGroup = segments[0] === '(auth)';
    if (!user && !inAuthGroup) {
      router.replace('/(auth)/login');
    } else if (user && inAuthGroup) {
      router.replace('/(tabs)');
    }
  }, [user, segments, router]);
}

function RootNavigator() {
  useAuthGate();
  const t = useT();
  const c = useNavColors();
  return (
    <Stack screenOptions={headerOptions(c)}>
      <Stack.Screen name="(auth)/login" options={{ headerShown: false }} />
      <Stack.Screen name="(tabs)" options={{ headerShown: false }} />
      {/* iOS 뒤로가기 버튼은 **이전 화면의 title** 을 라벨로 쓴다. 탭 그룹에는 title 이 없어
          세그먼트 이름인 "(tabs)" 가 그대로 노출됐다 — 라벨을 언어별 문구로 못박는다.
          (iOS·웹 전용 옵션이라 Android 에는 영향이 없다.) */}
      <Stack.Screen name="chat/[id]/index" options={{ title: '', headerBackTitle: t('nav.back_to_list') }} />
      <Stack.Screen name="chat/[id]/info" options={{ title: '' }} />
      <Stack.Screen name="chat/new" options={{ title: t('nav.new') }} />
      <Stack.Screen name="friends/requests" options={{ title: t('friends.requests') }} />
      <Stack.Screen name="friends/add" options={{ title: t('friends.add') }} />
    </Stack>
  );
}

export default function RootLayout() {
  return (
    <QueryClientProvider client={queryClient}>
      <SafeAreaProvider>
        <StatusBar style="auto" />
        <RootNavigator />
      </SafeAreaProvider>
    </QueryClientProvider>
  );
}
