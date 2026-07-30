/**
 * 계정 삭제 (§11-4 2-12 · 11-4-A) — **App Store 5.1.1(v) 필수**.
 *
 * 계정을 만들 수 있는 앱은 앱 안에서 삭제할 수 있어야 한다. 없으면 리젝 사유다.
 *
 * ## 웹 탈퇴와 정확히 같은 동작이다
 *
 * 서버는 웹과 같은 `WithdrawService` 를 쓴다 — 웹은 유예, 앱은 즉시처럼 갈라지면
 * **어느 쪽이 회사의 정책인지 아무도 답하지 못하게 된다.** 그래서 유예 일수도 서버가 알려주고
 * 화면은 그것을 그대로 보여준다.
 *
 * ## 재인증 수단을 서버가 정해 준다
 *
 * 소셜 전용 회원은 비밀번호를 **알 수 없다**(가입 시 무작위 UUID). 비밀번호 칸만 그리면
 * 그 사람은 계정을 지울 수 없고, 5.1.1(v)는 바로 그 사용자에게 삭제 수단을 요구한다.
 * 그래서 `withdrawalOptions()` 가 알려주는 수단만 그린다.
 */
import { useState } from 'react';
import { ScrollView, View } from 'react-native';

import { openWeb } from '../../src/config';
import { useRouter } from 'expo-router';

import type { ReauthProof, SocialProvider } from '../../src/api/types';
import { AuthError } from '../../src/data/authClient';
import {
  Body,
  Button,
  ConfirmSheet,
  ErrorBanner,
  Field,
  LinkText,
  Muted,
  Screen,
  SocialButton,
  Title,
} from '../../src/ui';
import { useDeleteAccount, useWithdrawalOptions } from '../../src/hooks/account';
import { useSessionStore } from '../../src/stores/session';
import { useT } from '../../src/i18n';
import type { MessageKey } from '../../src/i18n';

const PROVIDER_KEYS: Record<SocialProvider, MessageKey> = {
  apple: 'provider.apple',
  kakao: 'provider.kakao',
  naver: 'provider.naver',
  google: 'provider.google',
};

export default function WithdrawScreen() {
  const t = useT();
  const router = useRouter();
  const signOut = useSessionStore((s) => s.signOut);

  const { data: options } = useWithdrawalOptions();
  const remove = useDeleteAccount();

  const [password, setPassword] = useState('');
  const [pendingProof, setPendingProof] = useState<ReauthProof | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);

  function submit() {
    const proof = pendingProof;
    setPendingProof(null);
    if (!proof) return;
    setError(null);
    remove.mutate(proof, {
      onSuccess: (result) => {
        // 서버가 토큰을 폐기했으므로 앱도 세션을 비운다 — 아니면 다음 요청이 401 로 튕기고
        // 사용자는 "지웠는데 아직 로그인돼 있다"를 본다.
        setDone(
          result.purge_at
            ? t('withdraw.done_grace', { date: formatDate(result.purge_at) })
            : t('withdraw.done_immediate'),
        );
      },
      onError: (e) =>
        setError(e instanceof AuthError ? t('login.error.invalid_credentials') : t('common.error')),
    });
  }

  // 삭제가 끝나면 결과만 남긴다 — 여기서 바로 로그아웃하면 무슨 일이 일어났는지 읽을 새가 없다.
  if (done) {
    return (
      <Screen>
        <View className="flex-1 justify-center gap-4 px-8">
          <Title className="text-2xl">{t('withdraw.title')}</Title>
          <Body>{done}</Body>
          <Button
            label={t('common.confirm')}
            className="mt-2"
            onPress={() => {
              signOut();
              router.replace('/(auth)/login');
            }}
          />
        </View>
      </Screen>
    );
  }

  return (
    <Screen>
      <ScrollView contentContainerClassName="gap-3 px-4 py-5">
        <Body>{t('withdraw.lead')}</Body>
        {/* 무슨 일이 일어나는지를 **누르기 전에** 적는다 — 삭제인지 비활성인지가 여기서 갈린다. */}
        <View className="rounded-xl bg-neutral-100 px-4 py-3 dark:bg-neutral-800">
          <Body className="text-sm">
            {options && options.grace_days > 0
              ? t('withdraw.grace', { days: options.grace_days })
              : t('withdraw.immediate')}
          </Body>
        </View>

        <ErrorBanner message={error} />

        {options?.has_password ? (
          <View className="gap-2">
            <Muted>{t('withdraw.confirm_password')}</Muted>
            <Field
              placeholder={t('withdraw.password_placeholder')}
              secureTextEntry
              autoCapitalize="none"
              value={password}
              onChangeText={setPassword}
            />
            <Button
              label={t('withdraw.submit')}
              variant="danger"
              disabled={!password || remove.isPending}
              onPress={() => setPendingProof({ kind: 'password', password })}
            />
          </View>
        ) : null}

        {/* 소셜 전용 회원의 유일한 경로다 — 비밀번호가 없어도 지울 수 있어야 한다. */}
        {(options?.social_providers ?? []).map((provider) => (
          <View key={provider} className="gap-2">
            <Muted>{t('withdraw.confirm_social', { provider: t(PROVIDER_KEYS[provider]) })}</Muted>
            <SocialButton
              label={t(PROVIDER_KEYS[provider])}
              brand={provider}
              disabled={remove.isPending}
              onPress={() => setPendingProof({ kind: 'social', provider })}
            />
          </View>
        ))}

        {/* 수단이 하나도 없으면 **막다른 화면이 된다** — 버튼도 설명도 없는 빈 화면은
            "고장났나?"로 읽힌다. 여기까지 오는 것은 소셜 전용 회원인데 앱이 그 사람의
            소셜 재인증을 못 하는 경우다(서버가 `social_providers` 를 비워 보낸다).
            할 수 있는 일을 알려 준다 — 웹에는 그 경로가 있다. */}
        {options && !options.has_password && options.social_providers.length === 0 ? (
          <View className="gap-2 rounded-xl bg-neutral-100 px-4 py-3 dark:bg-neutral-800">
            <Body className="text-sm">{t('withdraw.no_method')}</Body>
            <LinkText
              label={t('withdraw.open_web')}
              onPress={() => openWeb('/profile')}
            />
          </View>
        ) : null}
      </ScrollView>

      <ConfirmSheet
        visible={!!pendingProof}
        title={t('withdraw.confirm_title')}
        message={
          options && options.grace_days > 0
            ? t('withdraw.grace', { days: options.grace_days })
            : t('withdraw.immediate')
        }
        confirmLabel={t('withdraw.submit')}
        cancelLabel={t('common.cancel')}
        destructive
        onConfirm={submit}
        onCancel={() => setPendingProof(null)}
      />
    </Screen>
  );
}

function formatDate(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}. ${d.getMonth() + 1}. ${d.getDate()}.`;
}
