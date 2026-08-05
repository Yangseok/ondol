/**
 * 방 찾기 (§13, D-219) — 목록에서 검색해 **누구나 들어올 수 있는 방**. 첫 탭이다.
 *
 * 초대라는 행위 자체가 없다: 방장이 아이디를 알아야 부를 수 있는 그룹과 달리, 공개 방은
 * 찾아오게 둔다. `read_only` 인 방은 방장만 쓰므로 사실상 **방송 채널**이 된다.
 *
 * §11-5 의 "채널 찾기"를 그대로 승격한 화면이다. 정원·비밀방(§16-3-A, D-221)이 이번에
 * 뒤따랐다 — 목록에 "12/30 🔒" 을 보여주고, 잠긴 방은 입장 전에 비밀번호를 받는다.
 */
import { useState } from 'react';
import { FlatList, View } from 'react-native';
import { useRouter } from 'expo-router';
import { Ionicons } from '@expo/vector-icons';

import type { ChannelCard } from '../../src/api/types';
import { ApiClientError } from '../../src/data/httpClient';
import { effectiveCapacity } from '../../src/data/rules';
import { Avatar, Body, Button, Divider, ErrorBanner, Field, Muted, Screen, Sheet, SheetItem } from '../../src/ui';
import { useChannels, useJoinChannel } from '../../src/hooks/invites';
import { useT } from '../../src/i18n';
import type { MessageKey } from '../../src/i18n';

/** 서버 오류 코드 → 문구 키. `ApiClientError` 가 아니면(목업은 `Error.message`가 코드다) 그대로 읽는다. */
function errorCode(e: unknown): string {
  if (e instanceof ApiClientError) return e.code;
  if (e instanceof Error) return e.message;
  return 'unknown';
}

const JOIN_ERROR_KEYS: Record<string, MessageKey> = {
  too_many_participants: 'channels.error.too_many_participants',
};

export default function RoomsScreen() {
  const t = useT();
  const router = useRouter();
  const [q, setQ] = useState('');
  const { data, isLoading } = useChannels(q);
  const join = useJoinChannel();
  /** 비밀번호를 물어보는 중인 방 — null 이면 시트가 닫혀 있다. */
  const [locked, setLocked] = useState<ChannelCard | null>(null);
  const [password, setPassword] = useState('');
  const [joinError, setJoinError] = useState<string | null>(null);

  const enter = (id: number) => router.push(`/chat/${id}`);

  function attemptJoin(item: ChannelCard) {
    if (item.joined) {
      enter(item.id);
      return;
    }
    if (item.locked) {
      setPassword('');
      setJoinError(null);
      setLocked(item);
      return;
    }
    join.mutate(
      { id: item.id },
      {
        onSuccess: () => enter(item.id),
        onError: (e) => setJoinError(t(JOIN_ERROR_KEYS[errorCode(e)] ?? 'channels.error.unknown')),
      },
    );
  }

  function submitPassword() {
    if (!locked) return;
    join.mutate(
      { id: locked.id, password },
      {
        onSuccess: () => {
          const id = locked.id;
          setLocked(null);
          enter(id);
        },
        onError: (e) => {
          const code = errorCode(e);
          setJoinError(
            code === 'wrong_password'
              ? t('room.password_prompt.wrong')
              : t('room.password_prompt.error.unknown'),
          );
        },
      },
    );
  }

  return (
    <Screen>
      {joinError && !locked ? (
        <View className="px-4 pt-3">
          <ErrorBanner message={joinError} />
        </View>
      ) : null}

      <View className="px-4 py-3">
        <Field
          placeholder={t('channels.search_placeholder')}
          autoCapitalize="none"
          autoCorrect={false}
          value={q}
          onChangeText={setQ}
        />
      </View>

      <FlatList
        data={data ?? []}
        keyExtractor={(c) => String(c.id)}
        renderItem={({ item }) => (
          <View className="flex-row items-center gap-3 px-4 py-3">
            <Avatar name={item.title} uri={item.avatar} />
            <View className="flex-1">
              <View className="flex-row items-center gap-1.5">
                <Body className="font-semibold" numberOfLines={1}>
                  {item.title}
                </Body>
                {/* 공지 채널은 들어가기 전에 알린다 — 못 쓰는 곳인 줄 모르고 들어가면 안 된다. */}
                {item.read_only ? <Ionicons name="megaphone-outline" size={13} color="#9ca3af" /> : null}
                {item.locked ? (
                  <Ionicons
                    name="lock-closed"
                    size={12}
                    color="#9ca3af"
                    accessibilityLabel={t('channels.locked_hint')}
                  />
                ) : null}
              </View>
              <Muted className="text-xs">
                {item.max_members != null
                  ? t('channels.members_capacity', {
                      n: item.participant_count,
                      max: effectiveCapacity(item.max_members),
                    })
                  : t('channels.members', { n: item.participant_count })}
                {item.read_only ? ` · ${t('channels.read_only')}` : ''}
              </Muted>
            </View>
            {/* 이미 참여 중이면 "열기" — 같은 버튼이 다른 일을 하지 않게 문구를 가른다. */}
            <Button
              label={item.joined ? t('channels.open') : t('channels.join')}
              variant={item.joined ? 'ghost' : 'primary'}
              disabled={join.isPending}
              className="px-3 py-2"
              onPress={() => attemptJoin(item)}
            />
          </View>
        )}
        ItemSeparatorComponent={Divider}
        ListEmptyComponent={
          <View className="p-6">
            <Muted>{isLoading ? t('list.loading') : t('channels.empty')}</Muted>
          </View>
        }
      />

      <Sheet visible={locked != null} onClose={() => setLocked(null)} title={t('room.password_prompt.title')}>
        <View className="gap-3 px-2 pb-1">
          <Field
            placeholder={t('room.password_prompt.placeholder')}
            secureTextEntry
            autoCapitalize="none"
            autoCorrect={false}
            value={password}
            onChangeText={setPassword}
          />
          <ErrorBanner message={joinError} />
          <Button label={t('room.password_prompt.submit')} disabled={join.isPending} onPress={submitPassword} />
        </View>
        <SheetItem label={t('room.password_prompt.cancel')} onPress={() => setLocked(null)} />
      </Sheet>
    </Screen>
  );
}
