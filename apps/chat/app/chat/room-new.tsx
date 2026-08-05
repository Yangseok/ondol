/**
 * 방 만들기 (§13, §16-3-A, D-221) — 이름 + 정원(선택) + 비밀번호(선택).
 *
 * 항상 **공개 채널**로 만든다 — 로비 모델의 "방"은 찾아지는 것이 핵심이라 비공개로 만들
 * 이유가 없다(아는 사람끼리 대화는 "새 대화"의 그룹 몫). 주소(slug)는 화면이 안 받는다 —
 * `generateRoomSlug()`가 임의로 만든다(§13-3, 사람이 아니라 URL이 읽을 값이라 충돌
 * 확률만 낮으면 충분하다).
 */
import { useState } from 'react';
import { View } from 'react-native';
import { useRouter } from 'expo-router';

import { ApiClientError } from '../../src/data/httpClient';
import { Body, Button, ErrorBanner, Field, Screen } from '../../src/ui';
import { useCreateRoom } from '../../src/hooks/invites';
import { useT } from '../../src/i18n';
import type { MessageKey } from '../../src/i18n';

function errorCode(e: unknown): string {
  if (e instanceof ApiClientError) return e.code;
  if (e instanceof Error) return e.message;
  return 'unknown';
}

const ERROR_KEYS: Record<string, MessageKey> = {
  title_required: 'room.create.error.title_required',
  capacity_too_low: 'room.create.error.capacity_too_low',
  capacity_too_high: 'room.create.error.capacity_too_high',
  password_too_short: 'room.create.error.password_too_short',
  password_too_long: 'room.create.error.password_too_long',
  channel_level_too_low: 'room.create.error.channel_level_too_low',
  slug_taken: 'room.create.error.slug_taken',
};

export default function CreateRoomScreen() {
  const t = useT();
  const router = useRouter();
  const [title, setTitle] = useState('');
  const [capacity, setCapacity] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState<string | null>(null);
  const create = useCreateRoom();

  function submit() {
    setError(null);
    // 빈 정원은 "정원 없음"(전역 기본)이다 — 숫자가 아닌 값을 그냥 무시한다(입력을 막기보다
    // 관대하게 받고, 서버가 최종 검증한다).
    const trimmedCapacity = capacity.trim();
    const maxMembers = trimmedCapacity === '' ? null : Number.parseInt(trimmedCapacity, 10);
    const trimmedPassword = password.trim();
    create.mutate(
      {
        title: title.trim(),
        maxMembers: Number.isNaN(maxMembers as number) ? null : maxMembers,
        password: trimmedPassword === '' ? null : trimmedPassword,
      },
      {
        onSuccess: (id) => router.replace(`/chat/${id}`),
        onError: (e) => setError(t(ERROR_KEYS[errorCode(e)] ?? 'room.create.error.unknown')),
      },
    );
  }

  return (
    <Screen>
      <View className="gap-3 px-4 py-4">
        <ErrorBanner message={error} />
        <Field
          placeholder={t('room.create.name_placeholder')}
          value={title}
          onChangeText={setTitle}
          autoCapitalize="none"
        />
        <Field
          placeholder={t('room.create.capacity_placeholder')}
          value={capacity}
          onChangeText={setCapacity}
          keyboardType="number-pad"
        />
        <Field
          placeholder={t('room.create.password_placeholder')}
          value={password}
          onChangeText={setPassword}
          secureTextEntry
          autoCapitalize="none"
          autoCorrect={false}
        />
        <Body className="text-xs text-neutral-500 dark:text-neutral-400">
          {t('room.create.password_hint')}
        </Body>
        <Button
          label={t('room.create.submit')}
          disabled={create.isPending || title.trim().length === 0}
          onPress={submit}
        />
      </View>
    </Screen>
  );
}
