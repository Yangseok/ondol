/**
 * 대화 목록 — 1:1/그룹을 한 목록에 두고 최근 활동 순으로 보여준다.
 * 서버의 `GET /api/v1/chat/conversations` 응답 한 줄이 그대로 한 행이다.
 */
import { useMemo, useState } from 'react';
import { FlatList, Pressable, RefreshControl, View } from 'react-native';
import { Ionicons } from '@expo/vector-icons';
import { useRouter } from 'expo-router';

import type { ConversationCard, ConversationSettingsPatch } from '../../src/api/types';
import { Avatar, Body, Divider, EmptyState, Muted, Screen, Sheet, SheetItem, UnreadBadge } from '../../src/ui';
import { MUTE_DURATIONS, isHiddenFromList, isMuted, sortConversations } from '../../src/data/rules';
import {
  displayAvatar,
  displayTitle,
  useConversationSettings,
  useConversations,
} from '../../src/hooks/chat';
import { usePullToRefresh } from '../../src/hooks/pullToRefresh';
import { listStamp } from '../../src/ui/time';
import { useSessionStore } from '../../src/stores/session';
import { useT } from '../../src/i18n';
import type { MessageKey } from '../../src/i18n';

/** 알림 끄기 기간 → 문구 키. 기간이 늘면 여기서 컴파일이 깨진다. */
const MUTE_LABELS: Record<string, MessageKey> = {
  '1': 'convo.mute_1h',
  '8': 'convo.mute_8h',
  '168': 'convo.mute_1w',
  null: 'convo.mute_forever',
};

function Row({ card, me, onLongPress }: { card: ConversationCard; me: number; onLongPress: () => void }) {
  const t = useT();
  const lang = useSessionStore((s) => s.lang);
  const router = useRouter();
  const title = displayTitle(card, me);
  const avatar = displayAvatar(card, me);
  const preview = card.last_message?.content ?? t('list.no_messages');
  const muted = isMuted(card.my_settings, new Date());
  const pinned = !!card.my_settings.pinned_at;

  return (
    <Pressable
      accessibilityRole="button"
      className="flex-row items-center gap-3 px-4 py-3 active:bg-neutral-50 dark:active:bg-neutral-900"
      onPress={() => router.push(`/chat/${card.id}`)}
      onLongPress={onLongPress}
      delayLongPress={350}
    >
      <Avatar name={title} uri={avatar} />
      <View className="flex-1">
        <View className="flex-row items-center gap-2">
          {/* 고정·알림 끔은 **아이콘으로만** 알린다 — 글자를 넣으면 제목이 밀린다. */}
          {pinned ? <Ionicons name="pin" size={13} color="#9ca3af" /> : null}
          <Body className="flex-1 font-semibold" numberOfLines={1}>
            {title}
          </Body>
          {muted ? <Ionicons name="notifications-off-outline" size={14} color="#9ca3af" /> : null}
          <Muted>{listStamp(card.updated_at, lang)}</Muted>
        </View>
        <View className="mt-0.5 flex-row items-center gap-2">
          <Muted className="flex-1" numberOfLines={1}>
            {preview}
          </Muted>
          <UnreadBadge count={card.unread} />
        </View>
        {/* 참여자 수는 여럿이 있는 대화에서만 뜻이 있다 — 1:1 에는 적지 않는다. */}
        {card.kind !== 'direct' ? (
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

  // 대화별 설정 (2-6) — 롱프레스로 연다.
  const [target, setTarget] = useState<ConversationCard | null>(null);
  const [muting, setMuting] = useState<ConversationCard | null>(null);
  const settings = useConversationSettings();

  /** 숨긴 대화는 빼고, 고정을 위로 — 판정과 정렬은 전부 `rules.ts` 다 (§11-0 방어 3). */
  const shown = useMemo(
    () =>
      sortConversations(
        (data ?? []).filter(
          (c) => !isHiddenFromList(c.my_settings, c.last_message?.created_at ?? null),
        ),
      ),
    [data],
  );

  /** 대상을 **먼저 집어** 보내고 그다음 시트를 닫는다 — 순서가 반대면 대상이 사라진 뒤에 부른다. */
  function patchTarget(patch: ConversationSettingsPatch) {
    const id = target?.id ?? muting?.id;
    setTarget(null);
    setMuting(null);
    if (id != null) settings.mutate({ id, patch });
  }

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
        data={shown}
        keyExtractor={(c) => String(c.id)}
        renderItem={({ item }) => <Row card={item} me={me} onLongPress={() => setTarget(item)} />}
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

      {/* 대화 롱프레스 → 고정 · 알림 · 숨기기 (2-6) */}
      <Sheet visible={!!target} onClose={() => setTarget(null)} title={t('convo.actions')}>
        <SheetItem
          label={target?.my_settings.pinned_at ? t('convo.unpin') : t('convo.pin')}
          onPress={() =>
            patchTarget({ pinned_at: target?.my_settings.pinned_at ? null : new Date().toISOString() })
          }
        />
        {target && isMuted(target.my_settings, new Date()) ? (
          <SheetItem label={t('convo.unmute')} onPress={() => patchTarget({ muted_until: null })} />
        ) : (
          <SheetItem
            label={t('convo.mute')}
            onPress={() => {
              setMuting(target);
              setTarget(null);
            }}
          />
        )}
        <SheetItem
          label={t('convo.hide')}
          onPress={() => patchTarget({ hidden_at: new Date().toISOString() })}
        />
        {/* 숨김이 나가기가 아니라는 사실을 **누르기 전에** 알린다. */}
        <Muted className="px-4 pb-1 text-xs">{t('convo.hide_hint')}</Muted>
        <SheetItem label={t('common.cancel')} onPress={() => setTarget(null)} />
      </Sheet>

      {/* 알림 끄기는 **기간을 고른다** — 끄고 켜는 두 상태로는 "잠깐만 조용히"가 표현되지 않는다. */}
      <Sheet visible={!!muting} onClose={() => setMuting(null)} title={t('convo.mute_for')}>
        {MUTE_DURATIONS.map((hours) => (
          <SheetItem
            key={String(hours)}
            label={t(MUTE_LABELS[String(hours)])}
            onPress={() =>
              patchTarget({
                muted_until:
                  hours === null
                    ? new Date(Date.now() + 100 * 365 * 86_400_000).toISOString()
                    : new Date(Date.now() + hours * 3_600_000).toISOString(),
              })
            }
          />
        ))}
        <SheetItem label={t('common.cancel')} onPress={() => setMuting(null)} />
      </Sheet>
    </Screen>
  );
}
