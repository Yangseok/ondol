import { Ionicons } from '@expo/vector-icons';
import { Tabs } from 'expo-router';

import { useT } from '../../src/i18n';
import { useUnreadTotal } from '../../src/hooks/chat';

export default function TabsLayout() {
  const t = useT();
  // 전체 안읽음은 탭 배지로 — 서버의 `/chat/unread_count` 와 같은 값이다.
  const { data: unread } = useUnreadTotal();

  return (
    <Tabs screenOptions={{ tabBarActiveTintColor: '#2563eb', headerShadowVisible: false }}>
      <Tabs.Screen
        name="index"
        options={{
          title: t('nav.conversations'),
          tabBarBadge: unread && unread > 0 ? unread : undefined,
          tabBarIcon: ({ color, size }) => <Ionicons name="chatbubbles-outline" color={color} size={size} />,
        }}
      />
      <Tabs.Screen
        name="new"
        options={{
          title: t('nav.new'),
          tabBarIcon: ({ color, size }) => <Ionicons name="create-outline" color={color} size={size} />,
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
