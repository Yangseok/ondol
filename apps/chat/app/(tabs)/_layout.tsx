/**
 * 탭 구성 (§11-2) — **친구 / 대화 / 설정**.
 *
 * 예전에는 `대화 / 새 대화 / 설정` 이었다. "새 대화"는 하루에 몇 번 쓰지 않는 **행동**인데
 * 탭 한 칸을 차지하고 있었고, 정작 매일 여는 **친구**가 없었다. 새 대화는 대화 탭 우상단
 * 버튼으로 옮겼다 — 탭은 "머무는 곳", 헤더 버튼은 "하는 일"이다.
 */
import { Ionicons } from '@expo/vector-icons';
import { Pressable } from 'react-native';
import { Tabs, useRouter } from 'expo-router';
import type { Href } from 'expo-router';

import { useT } from '../../src/i18n';
import { useUnreadTotal } from '../../src/hooks/chat';
import { usePendingRequestCount } from '../../src/hooks/friends';
import { headerOptions, useNavColors } from '../../src/ui/theme';

/** 헤더 우상단 아이콘 버튼 — 라벨은 접근성으로만 준다(공간이 좁다). */
function HeaderAction({ icon, label, href }: { icon: keyof typeof Ionicons.glyphMap; label: string; href: Href }) {
  const router = useRouter();
  const c = useNavColors();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      hitSlop={10}
      className="px-4"
      onPress={() => router.push(href)}
    >
      <Ionicons name={icon} size={22} color={c.text} />
    </Pressable>
  );
}

export default function TabsLayout() {
  const t = useT();
  const c = useNavColors();
  // 전체 안읽음은 탭 배지로 — 서버의 `/chat/unread_count` 와 같은 값이다.
  const { data: unread } = useUnreadTotal();
  // 받은 친구 요청도 배지로 — 처리할 것이 있다는 사실이 탭에서 보여야 한다.
  const { data: pending } = usePendingRequestCount();

  return (
    <Tabs
      screenOptions={{
        ...headerOptions(c),
        tabBarActiveTintColor: c.accent,
        tabBarInactiveTintColor: c.muted,
        tabBarStyle: { backgroundColor: c.surface, borderTopColor: c.border },
      }}
    >
      <Tabs.Screen
        name="friends"
        options={{
          title: t('nav.friends'),
          tabBarBadge: pending && pending > 0 ? pending : undefined,
          tabBarIcon: ({ color, size }) => <Ionicons name="people-outline" color={color} size={size} />,
          headerRight: () => <HeaderAction icon="person-add-outline" label={t('friends.add')} href="/friends/add" />,
        }}
      />
      <Tabs.Screen
        name="index"
        options={{
          title: t('nav.conversations'),
          tabBarBadge: unread && unread > 0 ? unread : undefined,
          tabBarIcon: ({ color, size }) => <Ionicons name="chatbubbles-outline" color={color} size={size} />,
          headerRight: () => <HeaderAction icon="create-outline" label={t('nav.new')} href="/chat/new" />,
        }}
      />
      <Tabs.Screen
        name="settings"
        options={{
          title: t('nav.settings'),
          tabBarIcon: ({ color, size }) => <Ionicons name="settings-outline" color={color} size={size} />,
        }}
      />
    </Tabs>
  );
}
