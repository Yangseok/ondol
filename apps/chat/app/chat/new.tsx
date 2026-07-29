/**
 * 새 대화 — 회원 검색 → 1명이면 1:1, 여러 명이면 그룹.
 *
 * 서버가 direct 를 중복 생성하지 않으므로(같은 두 사람이면 기존 대화 반환) 화면은
 * "이미 있으면 그 방으로 이동"만 하면 된다 — 중복 확인을 앱이 흉내 낼 필요가 없다.
 */
import { useState } from 'react';
import { FlatList, Pressable, View } from 'react-native';
import { Ionicons } from '@expo/vector-icons';
import { useRouter } from 'expo-router';

import { Avatar, Body, Button, Divider, Field, Muted, Screen } from '../../src/ui';
import { useCreateConversation, useUserSearch } from '../../src/hooks/chat';
import { useT } from '../../src/i18n';

export default function NewConversationScreen() {
  const t = useT();
  const router = useRouter();
  const [q, setQ] = useState('');
  const [title, setTitle] = useState('');
  const [selected, setSelected] = useState<{ id: number; name: string }[]>([]);
  const { data: results, isLoading } = useUserSearch(q);
  const create = useCreateConversation();

  const isGroup = selected.length > 1;

  const toggle = (user: { id: number; name: string }) =>
    setSelected((prev) =>
      prev.some((u) => u.id === user.id) ? prev.filter((u) => u.id !== user.id) : [...prev, user],
    );

  const start = async () => {
    if (!selected.length) return;
    const conv = await create.mutateAsync({
      kind: isGroup ? 'group' : 'direct',
      title,
      participantIds: selected.map((u) => u.id),
    });
    setSelected([]);
    setTitle('');
    setQ('');
    router.push(`/chat/${conv.id}`);
  };

  return (
    <Screen>
      {/* 공개 채널도 "대화를 시작하는" 길이라 같은 화면에서 간다 (§11-5).
          별도 탭으로 빼면 하루에 몇 번 쓰지 않는 칸이 하나 더 생긴다. */}
      <Pressable
        accessibilityRole="button"
        className="flex-row items-center gap-3 border-b border-neutral-100 px-4 py-3 active:bg-neutral-50 dark:border-neutral-800 dark:active:bg-neutral-900"
        onPress={() => router.push('/chat/channels')}
      >
        <Ionicons name="compass-outline" size={20} color="#6b7280" />
        <Body className="flex-1">{t('channels.title')}</Body>
        <Ionicons name="chevron-forward" size={18} color="#9ca3af" />
      </Pressable>

      <View className="gap-3 px-4 py-3">
        <Field
          value={q}
          onChangeText={setQ}
          placeholder={t('new.search_placeholder')}
          autoCapitalize="none"
          autoCorrect={false}
        />
        {selected.length > 0 ? (
          <View className="flex-row flex-wrap items-center gap-2">
            <Muted>{t('new.selected', { n: selected.length })}</Muted>
            {selected.map((u) => (
              <Pressable
                key={u.id}
                accessibilityRole="button"
                accessibilityLabel={u.name}
                onPress={() => toggle(u)}
                className="flex-row items-center gap-1 rounded-full bg-brand-soft px-3 py-1 dark:bg-brand-ink"
              >
                <Body className="text-sm text-brand-ink dark:text-white">{u.name}</Body>
                <Ionicons name="close" size={14} color="#1e3a8a" />
              </Pressable>
            ))}
          </View>
        ) : null}
        {isGroup ? (
          <Field value={title} onChangeText={setTitle} placeholder={t('new.group_title_placeholder')} />
        ) : null}
      </View>

      <FlatList
        data={results ?? []}
        keyExtractor={(u) => String(u.id)}
        ItemSeparatorComponent={Divider}
        renderItem={({ item }) => {
          const picked = selected.some((u) => u.id === item.id);
          return (
            <Pressable
              accessibilityRole="checkbox"
              accessibilityState={{ checked: picked }}
              onPress={() => toggle(item)}
              className="flex-row items-center gap-3 px-4 py-3 active:bg-neutral-50 dark:active:bg-neutral-900"
            >
              <Avatar name={item.name} uri={item.avatar} size={36} />
              <Body className="flex-1">{item.name}</Body>
              {picked ? <Ionicons name="checkmark-circle" size={22} color="#2563eb" /> : null}
            </Pressable>
          );
        }}
        ListEmptyComponent={
          <View className="px-4 py-6">
            <Muted>
              {q.trim().length === 0
                ? t('new.search_hint')
                : isLoading
                  ? t('list.loading')
                  : t('new.no_results')}
            </Muted>
          </View>
        }
      />

      {selected.length > 0 ? (
        <View className="border-t border-neutral-100 px-4 py-3 dark:border-neutral-800">
          <Button
            label={isGroup ? t('new.start_group') : t('new.start_direct')}
            disabled={create.isPending}
            onPress={start}
          />
        </View>
      ) : null}
    </Screen>
  );
}
