/**
 * 대화 목록 — 1:1/그룹을 한 목록에 두고 최근 활동 순으로 보여준다.
 * 서버의 `GET /api/v1/chat/conversations` 응답 한 줄이 그대로 한 행이다.
 */
import { FlatList, Pressable, RefreshControl, View } from 'react-native';
import { useRouter } from 'expo-router';

import type { ConversationCard } from '../../src/api/types';
import { Avatar, Body, Divider, EmptyState, Muted, Screen, UnreadBadge } from '../../src/ui';
import { displayTitle, useConversations } from '../../src/hooks/chat';
import { usePullToRefresh } from '../../src/hooks/pullToRefresh';
import { listStamp } from '../../src/ui/time';
import { useSessionStore } from '../../src/stores/session';
import { useT } from '../../src/i18n';

function Row({ card, me }: { card: ConversationCard; me: number }) {
  const t = useT();
  const lang = useSessionStore((s) => s.lang);
  const router = useRouter();
  const title = displayTitle(card, me);
  const preview = card.last_message?.content ?? t('list.no_messages');

  return (
    <Pressable
      accessibilityRole="button"
      className="flex-row items-center gap-3 px-4 py-3 active:bg-neutral-50 dark:active:bg-neutral-900"
      onPress={() => router.push(`/chat/${card.id}`)}
    >
      <Avatar name={title} />
      <View className="flex-1">
        <View className="flex-row items-center gap-2">
          <Body className="flex-1 font-semibold" numberOfLines={1}>
            {title}
          </Body>
          <Muted>{listStamp(card.updated_at, lang)}</Muted>
        </View>
        <View className="mt-0.5 flex-row items-center gap-2">
          <Muted className="flex-1" numberOfLines={1}>
            {preview}
          </Muted>
          <UnreadBadge count={card.unread} />
        </View>
        {card.kind === 'group' ? (
          <Muted className="mt-0.5 text-xs">
            {t('list.group_members', { n: card.participants.length })}
          </Muted>
        ) : null}
      </View>
    </Pressable>
  );
}

export default function ConversationsScreen() {
  const t = useT();
  const me = useSessionStore((s) => s.user?.id ?? 0);
  const { data, isLoading, refetch } = useConversations();
  // 스피너는 **당겼을 때만** — 배경 재조회에 물리면 iOS 에서 사라지지 않는다 (D-189).
  const { refreshing, onRefresh } = usePullToRefresh(refetch);

  if (!isLoading && data && data.length === 0) {
    return (
      <Screen>
        <EmptyState title={t('list.empty_title')} body={t('list.empty_body')} />
      </Screen>
    );
  }

  return (
    <Screen>
      <FlatList
        data={data ?? []}
        keyExtractor={(c) => String(c.id)}
        renderItem={({ item }) => <Row card={item} me={me} />}
        ItemSeparatorComponent={Divider}
        refreshControl={<RefreshControl refreshing={refreshing} onRefresh={onRefresh} />}
        ListEmptyComponent={
          isLoading ? (
            <View className="p-6">
              <Muted>{t('list.loading')}</Muted>
            </View>
          ) : null
        }
      />
    </Screen>
  );
}
