/**
 * 요청함 (§11-2) — 받은 요청과 보낸 요청을 한 화면에서 나눠 본다.
 *
 * 둘을 한 목록에 섞지 않는 이유: 할 수 있는 일이 다르다. 받은 요청은 **수락/거절**이고
 * 보낸 요청은 **취소**뿐이다. 섞으면 버튼이 행마다 달라져 목록이 읽히지 않는다.
 */
import { useState } from 'react';
import { FlatList, Pressable, View } from 'react-native';

import type { Friend } from '../../src/api/types';
import { Avatar, Body, Button, Divider, Muted, Screen } from '../../src/ui';
import { useFriends, useRemoveFriend, useRespondToRequest } from '../../src/hooks/friends';
import { useT } from '../../src/i18n';

type Tab = 'incoming' | 'outgoing';

function SegmentedTabs({ value, onChange }: { value: Tab; onChange: (t: Tab) => void }) {
  const t = useT();
  const items: { key: Tab; label: string }[] = [
    { key: 'incoming', label: t('requests.incoming') },
    { key: 'outgoing', label: t('requests.outgoing') },
  ];
  return (
    <View className="flex-row gap-2 px-4 py-3">
      {items.map((item) => {
        const active = item.key === value;
        return (
          <Pressable
            key={item.key}
            accessibilityRole="tab"
            accessibilityState={{ selected: active }}
            onPress={() => onChange(item.key)}
            className={`flex-1 rounded-xl px-4 py-2 ${
              active ? 'bg-brand' : 'bg-neutral-100 dark:bg-neutral-800'
            }`}
          >
            <Body className={`text-center font-semibold ${active ? 'text-white' : ''}`}>{item.label}</Body>
          </Pressable>
        );
      })}
    </View>
  );
}

export default function RequestsScreen() {
  const t = useT();
  const [tab, setTab] = useState<Tab>('incoming');
  const { data, isLoading } = useFriends(tab);
  const respond = useRespondToRequest();
  const cancel = useRemoveFriend();

  function renderRow(friend: Friend) {
    return (
      <View className="flex-row items-center gap-3 px-4 py-3">
        <Avatar name={friend.user.name} uri={friend.user.avatar} />
        <Body className="flex-1 font-semibold" numberOfLines={1}>
          {friend.user.name}
        </Body>
        {tab === 'incoming' ? (
          <View className="flex-row gap-2">
            <Button
              label={t('requests.accept')}
              onPress={() => respond.mutate({ userId: friend.user.id, accept: true })}
              className="px-3 py-2"
            />
            <Button
              label={t('requests.reject')}
              variant="ghost"
              onPress={() => respond.mutate({ userId: friend.user.id, accept: false })}
              className="px-3 py-2"
            />
          </View>
        ) : (
          <Button
            label={t('requests.cancel')}
            variant="ghost"
            onPress={() => cancel.mutate(friend.user.id)}
            className="px-3 py-2"
          />
        )}
      </View>
    );
  }

  return (
    <Screen>
      <SegmentedTabs value={tab} onChange={setTab} />
      <FlatList
        data={data ?? []}
        keyExtractor={(f) => String(f.user.id)}
        renderItem={({ item }) => renderRow(item)}
        ItemSeparatorComponent={Divider}
        ListEmptyComponent={
          <View className="p-6">
            <Muted>
              {isLoading
                ? t('list.loading')
                : tab === 'incoming'
                  ? t('requests.empty_incoming')
                  : t('requests.empty_outgoing')}
            </Muted>
          </View>
        }
      />
    </Screen>
  );
}
