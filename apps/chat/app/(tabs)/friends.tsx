/**
 * 친구 목록 (§11-2) — 탭 재편의 첫 칸.
 *
 * 승인제(요청 → 수락)를 택한 이유는 스팸의 입구다: 아이디 검색만으로 일방적 연결이 되면
 * 그 입구가 그대로 열린다. 그래서 이 목록에는 **서로 수락한 사이**만 들어온다.
 *
 * 탭하면 그 사람과의 1:1 대화로 간다 — 이미 있으면 그 대화가 열리고(서버의 `direct_key` UNIQUE),
 * 없으면 만들어진다. 친구 목록에서 대화까지의 거리가 한 번이어야 목록이 쓸모가 있다.
 */
import { useMemo, useState } from 'react';
import { FlatList, Pressable, RefreshControl, View } from 'react-native';
import { useRouter } from 'expo-router';
import { Ionicons } from '@expo/vector-icons';

import type { Friend } from '../../src/api/types';
import { Avatar, Body, ConfirmSheet, Divider, EmptyState, Field, Muted, Screen, UnreadBadge } from '../../src/ui';
import { useFriends, usePendingRequestCount, useRemoveFriend } from '../../src/hooks/friends';
import { useCreateConversation } from '../../src/hooks/chat';
import { usePullToRefresh } from '../../src/hooks/pullToRefresh';
import { useT } from '../../src/i18n';

function FriendRow({ friend, onOpenChat, onRemove }: { friend: Friend; onOpenChat: () => void; onRemove: () => void }) {
  return (
    <Pressable
      accessibilityRole="button"
      className="flex-row items-center gap-3 px-4 py-3 active:bg-neutral-50 dark:active:bg-neutral-900"
      onPress={onOpenChat}
      onLongPress={onRemove}
    >
      <Avatar name={friend.user.name} uri={friend.user.avatar} />
      <Body className="flex-1 font-semibold" numberOfLines={1}>
        {friend.user.name}
      </Body>
      <Ionicons name="chatbubble-outline" size={20} color="#9ca3af" />
    </Pressable>
  );
}

export default function FriendsScreen() {
  const t = useT();
  const router = useRouter();
  const [q, setQ] = useState('');
  const [removing, setRemoving] = useState<Friend | null>(null);

  const { data, isLoading, refetch } = useFriends('accepted');
  // 스피너는 **당겼을 때만** — 배경 재조회에 물리면 iOS 에서 사라지지 않는다 (D-189).
  const { refreshing, onRefresh } = usePullToRefresh(refetch);
  const { data: pending } = usePendingRequestCount();
  const createConversation = useCreateConversation();
  const removeFriend = useRemoveFriend();

  // 검색은 **이미 받아온 목록 안에서** 거른다 — 친구 수에 상한(2000)이 있어 서버 왕복이 필요 없다.
  const shown = useMemo(() => {
    const needle = q.trim().toLowerCase();
    if (!needle) return data ?? [];
    return (data ?? []).filter((f) => f.user.name.toLowerCase().includes(needle));
  }, [data, q]);

  function openChat(friend: Friend) {
    createConversation.mutate(
      { kind: 'direct', title: '', participantIds: [friend.user.id] },
      { onSuccess: (conv) => router.push(`/chat/${conv.id}`) },
    );
  }

  function doRemove() {
    const id = removing?.user.id;
    setRemoving(null);
    if (id != null) removeFriend.mutate(id);
  }

  return (
    <Screen>
      <View className="flex-row gap-2 px-4 pb-2 pt-1">
        <Field
          className="flex-1"
          placeholder={t('friends.search_placeholder')}
          autoCapitalize="none"
          autoCorrect={false}
          value={q}
          onChangeText={setQ}
        />
      </View>

      {/* 요청함은 목록 위 한 줄로 — 배지가 여기 있어야 "처리할 것이 있다"가 목록을 열자마자 보인다. */}
      <Pressable
        accessibilityRole="button"
        className="flex-row items-center gap-3 border-y border-neutral-100 px-4 py-3 active:bg-neutral-50 dark:border-neutral-800 dark:active:bg-neutral-900"
        onPress={() => router.push('/friends/requests')}
      >
        <Ionicons name="person-add-outline" size={20} color="#6b7280" />
        <Body className="flex-1">{t('friends.requests')}</Body>
        <UnreadBadge count={pending ?? 0} />
        <Ionicons name="chevron-forward" size={18} color="#9ca3af" />
      </Pressable>

      <FlatList
        data={shown}
        keyExtractor={(f) => String(f.user.id)}
        renderItem={({ item }) => (
          <FriendRow friend={item} onOpenChat={() => openChat(item)} onRemove={() => setRemoving(item)} />
        )}
        ItemSeparatorComponent={Divider}
        refreshControl={<RefreshControl refreshing={refreshing} onRefresh={onRefresh} />}
        ListEmptyComponent={
          isLoading ? (
            <View className="p-6">
              <Muted>{t('list.loading')}</Muted>
            </View>
          ) : q.trim() ? (
            <View className="p-6">
              <Muted>{t('friends.no_match')}</Muted>
            </View>
          ) : (
            <View className="pt-16">
              <EmptyState title={t('friends.empty_title')} body={t('friends.empty_body')} />
            </View>
          )
        }
      />

      {/* 친구 끊기 — 되돌릴 수 있지만(다시 요청하면 된다) 상대에게 보이는 변화라 한 번 묻는다. */}
      <ConfirmSheet
        visible={!!removing}
        title={t('friends.remove')}
        message={t('friends.remove_confirm', { name: removing?.user.name ?? '' })}
        confirmLabel={t('friends.remove')}
        cancelLabel={t('common.cancel')}
        destructive
        onConfirm={doRemove}
        onCancel={() => setRemoving(null)}
      />
    </Screen>
  );
}
