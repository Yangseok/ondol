/**
 * 로그인 화면 (§11-1) — **자체 계정은 앱 안 폼, 소셜은 브라우저 왕복**의 하이브리드.
 *
 * 왜 앱 안에서 비밀번호를 받는가: 이 앱은 인증 서버와 같은 조직이 만든 **1st-party** 라,
 * 브라우저 왕복(RFC 8252)의 핵심 이점(서드파티에 비밀번호를 주지 않는 것)이 성립하지 않는다.
 * 남는 것은 왕복 UX 비용뿐이다. 단 OAuth2 ROPC 는 쓰지 않는다 — 폐기된 그랜트를 뼈대에 심으면
 * 파생 사이트가 전부 물려받는다. 대신 1st-party 전용 엔드포인트를 따로 둔다.
 *
 * 반면 **소셜(카카오·네이버·구글·Apple)은 계속 브라우저/네이티브 시트**다 — 그쪽 비밀번호는
 * 우리가 만질 수 없다.
 */
import { useState } from 'react';
import { Controller, useForm } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { Image, KeyboardAvoidingView, Platform, ScrollView, Switch, View } from 'react-native';
import { z } from 'zod';

import type { AuthErrorCode, CaptchaChallenge, SocialProvider, WithdrawalPending } from '../../src/api/types';
import { absoluteUrl, openWeb } from '../../src/config';
import { AuthError, WEB_LINKS, authClient } from '../../src/data/authClient';
import {
  Body,
  Button,
  Divider,
  ErrorBanner,
  Field,
  LabeledDivider,
  LinkText,
  Muted,
  Screen,
  SocialButton,
  Title,
} from '../../src/ui';
import { useSessionStore } from '../../src/stores/session';
import { useT } from '../../src/i18n';
import type { MessageKey } from '../../src/i18n';

/** 폼 검증은 **형식만** 본다 — 자격 판정은 서버의 몫이다(여기서 흉내 내면 규칙이 둘이 된다). */
const schema = z.object({
  loginId: z.string().trim().min(1),
  password: z.string().min(1),
  captchaAnswer: z.string().optional(),
});
type FormValues = z.infer<typeof schema>;

/** 서버 오류 코드 → 문구 키. 코드가 늘면 여기서 컴파일이 깨진다(Record 가 전수를 요구). */
const ERROR_KEYS: Record<AuthErrorCode, MessageKey> = {
  invalid_credentials: 'login.error.invalid_credentials',
  captcha_required: 'login.error.captcha_required',
  too_many_attempts: 'login.error.too_many_attempts',
  dormant_account: 'login.error.dormant_account',
  client_not_first_party: 'login.error.client_not_first_party',
  client_disabled: 'login.error.client_disabled',
  provider_disabled: 'login.error.provider_disabled',
  provider_unavailable: 'login.error.provider_unavailable',
  invalid_social_token: 'login.error.invalid_social_token',
  social_email_taken: 'login.error.social_email_taken',
  // 이 코드는 배너가 아니라 **복구를 묻는 화면**으로 간다(아래 pending 분기).
  withdrawal_pending: 'withdrawal.title',
};

export default function LoginScreen() {
  const t = useT();
  const signIn = useSessionStore((s) => s.signIn);

  const [errorCode, setErrorCode] = useState<AuthErrorCode | null>(null);
  /** 캡차는 **문제와 함께** 온다 — 값이 있으면 그 문제를 그리고 답을 받는다. */
  const [challenge, setChallenge] = useState<CaptchaChallenge | null>(null);
  const [pending, setPending] = useState<WithdrawalPending | null>(null);
  const [remember, setRemember] = useState(true);
  const [busy, setBusy] = useState(false);

  const { control, handleSubmit, getValues, resetField } = useForm<FormValues>({
    resolver: zodResolver(schema),
    defaultValues: { loginId: '', password: '', captchaAnswer: '' },
  });

  /** 오류 처리를 한 곳에 모은다 — 폼 제출과 복구 시도가 같은 규칙을 타야 한다. */
  function handleFailure(e: unknown) {
    if (e instanceof AuthError) {
      setErrorCode(e.code);
      if (e.extra?.challenge) setChallenge(e.extra.challenge);
      if (e.extra?.pending) setPending(e.extra.pending);
      return;
    }
    setErrorCode(null);
    setNetworkError(true);
  }
  const [networkError, setNetworkError] = useState(false);

  function clearErrors() {
    setErrorCode(null);
    setNetworkError(false);
  }

  const onSubmit = handleSubmit(async (values) => {
    clearErrors();
    setBusy(true);
    try {
      const session = await authClient.login({
        loginId: values.loginId,
        password: values.password,
        captcha:
          challenge && values.captchaAnswer
            ? { id: challenge.id, answer: values.captchaAnswer }
            : undefined,
      });
      signIn(session, remember);
    } catch (e) {
      handleFailure(e);
      // 새 문제가 왔으므로 이전 답은 지운다 — 남아 있으면 사용자가 고쳤는지 알 수 없다.
      resetField('captchaAnswer');
    } finally {
      setBusy(false);
    }
  });

  async function onSocial(provider: SocialProvider) {
    clearErrors();
    setBusy(true);
    try {
      signIn(await authClient.loginWithSocial(provider), remember);
    } catch (e) {
      handleFailure(e);
    } finally {
      setBusy(false);
    }
  }

  async function onRestore() {
    setBusy(true);
    try {
      const { loginId, password } = getValues();
      signIn(await authClient.restoreWithdrawal(loginId, password), remember);
    } catch (e) {
      handleFailure(e);
    } finally {
      setBusy(false);
      setPending(null);
    }
  }

  const banner = networkError
    ? t('login.error.network')
    : errorCode && errorCode !== 'withdrawal_pending'
      ? t(ERROR_KEYS[errorCode])
      : null;

  // 유예 중 계정 — **조용히 되살리지 않고 묻는다**. 사용자가 "삭제"를 눌렀는데 로그인 한 번으로
  // 계정이 살아나는 동작은 삭제가 아니라 비활성화로 읽힌다 (§11-4-A 선결 2).
  if (pending) {
    return (
      <Screen>
        <View className="flex-1 justify-center gap-4 px-8">
          <Title className="text-2xl">{t('withdrawal.title')}</Title>
          <Body>{t('withdrawal.body', { date: formatDate(pending.purge_at) })}</Body>
          <Button label={t('withdrawal.restore')} disabled={busy} onPress={onRestore} className="mt-2" />
          <Button
            label={t('withdrawal.keep')}
            variant="ghost"
            disabled={busy}
            onPress={() => {
              setPending(null);
              clearErrors();
            }}
          />
        </View>
      </Screen>
    );
  }

  return (
    <Screen>
      <KeyboardAvoidingView className="flex-1" behavior={Platform.OS === 'ios' ? 'padding' : undefined}>
        <ScrollView
          contentContainerClassName="flex-grow justify-center gap-3 px-8 py-10"
          keyboardShouldPersistTaps="handled"
        >
          <Title className="text-2xl">{t('login.title')}</Title>
          <Body className="mb-2">{t('login.subtitle')}</Body>

          <ErrorBanner message={banner} />

          <Controller
            control={control}
            name="loginId"
            render={({ field: { onChange, onBlur, value } }) => (
              <Field
                placeholder={t('login.id_placeholder')}
                autoCapitalize="none"
                autoCorrect={false}
                autoComplete="username"
                textContentType="username"
                returnKeyType="next"
                value={value}
                onBlur={onBlur}
                onChangeText={onChange}
              />
            )}
          />
          <Controller
            control={control}
            name="password"
            render={({ field: { onChange, onBlur, value } }) => (
              <Field
                placeholder={t('login.password_placeholder')}
                secureTextEntry
                autoCapitalize="none"
                autoComplete="password"
                textContentType="password"
                returnKeyType="go"
                onSubmitEditing={onSubmit}
                value={value}
                onBlur={onBlur}
                onChangeText={onChange}
              />
            )}
          />

          {/* 캡차는 **요구받은 뒤에만** 나타난다 — 처음부터 보이면 정상 사용자에게 비용만 준다 (D-091).
              그리고 입력칸만 두지 않는다: 무엇을 보고 답하는지가 화면에 있어야 한다. */}
          {challenge ? (
            <View className="gap-2 rounded-xl border border-neutral-200 p-3 dark:border-neutral-800">
              {challenge.kind === 'arithmetic' && challenge.question ? (
                <Title className="text-center text-2xl tracking-widest">{challenge.question} = ?</Title>
              ) : null}
              {challenge.kind === 'image' && challenge.image_url ? (
                <Image
                  accessibilityLabel={t('login.captcha_placeholder')}
                  source={{ uri: absoluteUrl(challenge.image_url) }}
                  style={{ height: 64, width: '100%' }}
                  resizeMode="contain"
                />
              ) : null}
              <Controller
                control={control}
                name="captchaAnswer"
                render={({ field: { onChange, onBlur, value } }) => (
                  <Field
                    placeholder={t('login.captcha_placeholder')}
                    autoCapitalize="none"
                    autoCorrect={false}
                    keyboardType={challenge.kind === 'arithmetic' ? 'number-pad' : 'default'}
                    returnKeyType="go"
                    onSubmitEditing={onSubmit}
                    value={value}
                    onBlur={onBlur}
                    onChangeText={onChange}
                  />
                )}
              />
              <Muted>{t('login.captcha_hint')}</Muted>
            </View>
          ) : null}

          <View className="mt-1 flex-row items-center justify-between">
            <Muted>{t('login.remember')}</Muted>
            <Switch value={remember} onValueChange={setRemember} />
          </View>

          <Button label={t('login.submit')} disabled={busy} onPress={onSubmit} className="mt-1" />

          <View className="mt-1 flex-row justify-center gap-6">
            <LinkText label={t('login.signup')} onPress={() => openWeb(WEB_LINKS.signup)} />
            <LinkText label={t('login.forgot')} onPress={() => openWeb(WEB_LINKS.forgotPassword)} />
          </View>

          <LabeledDivider label={t('login.or')} />

          {/* Apple 은 **iOS 최상단**이 규정이고, 다른 플랫폼에서는 감춘다 (§11-1). */}
          {Platform.OS === 'ios' ? (
            <SocialButton label={t('login.social.apple')} brand="apple" disabled={busy} onPress={() => onSocial('apple')} />
          ) : null}
          <SocialButton label={t('login.social.kakao')} brand="kakao" disabled={busy} onPress={() => onSocial('kakao')} />
          <SocialButton label={t('login.social.naver')} brand="naver" disabled={busy} onPress={() => onSocial('naver')} />
          <SocialButton label={t('login.social.google')} brand="google" disabled={busy} onPress={() => onSocial('google')} />

          <Divider />
        </ScrollView>
      </KeyboardAvoidingView>
    </Screen>
  );
}

/** 영구 삭제 예정일 — 사용자가 남은 시간을 판단할 수 있어야 한다. */
function formatDate(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}. ${d.getMonth() + 1}. ${d.getDate()}.`;
}
