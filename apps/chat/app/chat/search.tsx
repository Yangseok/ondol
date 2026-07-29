/**
 * 메시지 검색 (§11-4 2-7).
 *
 * `conversation` 질의가 있으면 **그 대화 안에서만**, 없으면 내가 참여한 모든 대화에서 찾는다 —
 * 대화방에서 열면 전자, 목록에서 열면 후자다. 같은 화면이 둘을 다 한다.
 *
 * 열람 범위(`history_visibility`)는 서버가 함께 적용한다 — 검색이 그 정책의 뒷문이 되면
 * "가입 전 대화는 안 보인다"는 약속이 검색 한 번으로 무너진다.
 */
import { useState } from 'react';
import { FlatList, Pressable, View } from 'react-native';
import { useLocalSearchParams, useRouter } from 'expo-router';

import { Body, Divider, Field, Muted, Screen } from '../../src/ui';
import { useMessageSearch } from '../../src/hooks/chat';
import { listStamp } from '../../src/ui/time';
import { useSessionStore } from '../../src/stores/session';
import { useT } from '../../src/i18n';

export default function MessageSearchScreen() {
  const t = useT();
  const router = useRouter();
  const lang = useSessionStore((s) => s.lang);
  const { conversation } = useLocalSearchParams<{ conversation?: string }>();
  const scoped = conversation ? Number(conversation) : null;

  const [q, setQ] = useState('');
  const { data, isFetching } = useMessageSearch(q, scoped);

  return (
    <Screen>
      <View className="gap-1 px-4 py-3">
        <Field
          placeholder={t('search.placeholder')}
          autoCapitalize="none"
          autoCorrect={false}
          autoFocus
          returnKeyType="search"
          value={q}
          onChangeText={setQ}
        />
        <Muted>{t('search.hint')}</Muted>
      </View>

      <FlatList
        data={data ?? []}
        keyExtractor={(hit) => String(hit.message.id)}
        renderItem={({ item }) => (
          <Pressable
            accessibilityRole="button"
            className="gap-1 px-4 py-3 active:bg-neutral-50 dark:active:bg-neutral-900"
            onPress={() => router.push(`/chat/${item.conversation_id}`)}
          >
            <View className="flex-row items-center gap-2">
              {/* 어느 대화인지가 먼저다 — 전체 검색에서는 그것이 결과를 고르는 기준이 된다. */}
              <Body className="flex-1 font-semibold" numberOfLines={1}>
                {item.conversation_title}
              </Body>
              <Muted className="text-xs">{listStamp(item.message.created_at, lang)}</Muted>
            </View>
            <Muted numberOfLines={2}>{item.message.content}</Muted>
            <Muted className="text-xs">{item.message.sender_name}</Muted>
          </Pressable>
        )}
        ItemSeparatorComponent={Divider}
        ListEmptyComponent={
          q.trim() && !isFetching ? (
            <View className="p-6">
              <Muted>{t('search.empty')}</Muted>
            </View>
          ) : null
        }
      />
    </Screen>
  );
}
