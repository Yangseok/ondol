/**
 * 탭 구성 (§13, D-219) — **방 찾기 / 내 대화 / 사람 / 설정**, 아이콘 전용(라벨 없음).
 *
 * 예전엔 `친구 / 대화 / 설정`(D-185)이었고 첫 탭이 친구였다 — 그 결과 아이디를 아는 사람이
 * 없으면 아무것도 시작되지 않는 앱이 됐다. **친구는 대화의 전제조건이 아니라 결과물이어야
 * 한다**는 결론으로 순서를 뒤집었다: 첫 탭을 누구나 들어올 수 있는 방 목록(§11-5에서 이미
 * 만든 화면, 이 파일의 `index.tsx`로 승격 — 아래 주석 참고)으로 바꾸고, 사람은 방에서 만난 뒤
 * 이어가는 곳으로 뒤로 뺐다.
 *
 * 라벨을 없앤 이유: "친구"보다 가벼운 이름을 고민하다, **어떤 이름을 붙이든 그 이름이
 * 관계의 성격을 규정해버린다**는 걸 확인했다("연락처"는 일방향이라 승인제 구조와 어긋난다).
 * 그래서 이름 자체를 만들지 않기로 했다 — 탭바 라벨을 없애면 그 자리에 넣을 단어가 아예
 * 필요 없어진다(카카오톡·인스타·디스코드가 같은 패턴). 화면 안 문구는 명사 대신 동사로
 * 우회한다("친구 추가" 대신 "추가"). 헤더 타이틀(위 제목줄)에는 여전히 중립적인 이름이
 * 필요해 `nav.rooms`/`nav.people` 키를 새로 뒀다.
 *
 * "새 대화"는 여전히 대화 탭 우상단 버튼이다(D-185의 "탭은 머무는 곳, 헤더 버튼은 하는 일"
 * 규칙은 유지) — 그 규칙 자체는 번복되지 않았다.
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
        // 라벨은 없애되(위 주석 참고) 접근성 라벨은 각 Screen 에서 그대로 준다 —
        // 스크린리더와 스토어 심사는 화면에 안 보이는 이 값을 본다.
        tabBarShowLabel: false,
      }}
    >
      {/* 첫 탭 — 누구나 들어올 수 있는 방 목록. 여기가 입구다.
          expo-router 는 파일명이 `index` 인 화면을 그룹의 기본 경로로 삼는다 — Tabs.Screen
          의 나열 순서가 아니라 **파일명**이 "/(tabs)" 진입 시 뜨는 화면을 정한다. 그래서 방
          찾기 화면을 `index.tsx`로 두고, 옮겨난 대화 목록을 `chats.tsx`로 이름 지었다. */}
      <Tabs.Screen
        name="index"
        options={{
          title: t('nav.rooms'),
          tabBarAccessibilityLabel: t('nav.rooms'),
          // 아래 "내 대화"와 같은 말풍선 계열이면 탭바에서 구분이 안 된다 — 나침반으로 가른다.
          tabBarIcon: ({ color, size }) => <Ionicons name="compass-outline" color={color} size={size} />,
          headerRight: () => (
            <HeaderAction icon="add-circle-outline" label={t('channels.create')} href="/chat/room-new" />
          ),
        }}
      />
      <Tabs.Screen
        name="chats"
        options={{
          title: t('nav.conversations'),
          tabBarAccessibilityLabel: t('nav.conversations'),
          tabBarBadge: unread && unread > 0 ? unread : undefined,
          tabBarIcon: ({ color, size }) => <Ionicons name="chatbubbles-outline" color={color} size={size} />,
          headerRight: () => <HeaderAction icon="create-outline" label={t('nav.new')} href="/chat/new" />,
        }}
      />
      {/* 방에서 만난 사람과 이어가는 곳 — 이름을 붙이지 않는다(위 주석 참고). */}
      <Tabs.Screen
        name="friends"
        options={{
          title: t('nav.people'),
          tabBarAccessibilityLabel: t('nav.people'),
          tabBarBadge: pending && pending > 0 ? pending : undefined,
          tabBarIcon: ({ color, size }) => <Ionicons name="people-outline" color={color} size={size} />,
          headerRight: () => <HeaderAction icon="person-add-outline" label={t('friends.add')} href="/friends/add" />,
        }}
      />
      <Tabs.Screen
        name="settings"
        options={{
          title: t('nav.settings'),
          tabBarAccessibilityLabel: t('nav.settings'),
          tabBarIcon: ({ color, size }) => <Ionicons name="settings-outline" color={color} size={size} />,
        }}
      />
    </Tabs>
  );
}
