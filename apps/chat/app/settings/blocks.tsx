/**
 * 차단 목록 (§11-3) — 차단은 되돌릴 수 있어야 한다.
 *
 * 차단 자체는 대화방에서 하지만, **해제할 자리**는 여기다: 차단하고 나면 그 사람의 메시지가
 * 접히므로 대화방에서 해제 버튼을 찾을 수가 없다. 되돌릴 수 없는 것처럼 보이는 동작은
 * 사용자가 쓰기를 주저한다.
 */
import { FlatList, View } from 'react-native';

import { Avatar, Body, Button, Divider, Muted, Screen } from '../../src/ui';
import { useBlocks, useUnblockUser } from '../../src/hooks/moderation';
import { useT } from '../../src/i18n';

export default function BlocksScreen() {
  const t = useT();
  const { data, isLoading } = useBlocks();
  const unblock = useUnblockUser();

  return (
    <Screen>
      <FlatList
        data={data ?? []}
        keyExtractor={(b) => String(b.user.id)}
        renderItem={({ item }) => (
          <View className="flex-row items-center gap-3 px-4 py-3">
            <Avatar name={item.user.name} uri={item.user.avatar} />
            <Body className="flex-1 font-semibold" numberOfLines={1}>
              {item.user.name}
            </Body>
            <Button
              label={t('blocks.unblock')}
              variant="ghost"
              disabled={unblock.isPending}
              onPress={() => unblock.mutate(item.user.id)}
              className="px-3 py-2"
            />
          </View>
        )}
        ItemSeparatorComponent={Divider}
        ListEmptyComponent={
          <View className="p-6">
            <Muted>{isLoading ? t('list.loading') : t('blocks.empty')}</Muted>
          </View>
        }
      />
    </Screen>
  );
}
