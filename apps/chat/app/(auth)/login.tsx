/**
 * 로그인 화면 (M1 자리) — 지금은 버튼 하나로 세션을 연다.
 *
 * 서버를 붙일 때 이 버튼이 하는 일: `expo-auth-session` 으로 PKCE 코드 챌린지를 만들고
 * `/oauth/authorize` 를 시스템 브라우저로 열어 코드를 받아 `/api/oauth/token` 과 교환한 뒤,
 * access/refresh 토큰을 expo-secure-store 에 저장한다(D-137 §4). 화면 구성은 그대로다.
 */
import { View } from 'react-native';

import { Body, Button, Screen, Title } from '../../src/ui';
import { useSessionStore } from '../../src/stores/session';
import { useT } from '../../src/i18n';

export default function LoginScreen() {
  const t = useT();
  const signIn = useSessionStore((s) => s.signIn);

  return (
    <Screen>
      <View className="flex-1 justify-center gap-3 px-8">
        <Title className="text-2xl">{t('login.title')}</Title>
        <Body>{t('login.subtitle')}</Body>
        <Button label={t('login.cta')} className="mt-4" onPress={signIn} />
      </View>
    </Screen>
  );
}
