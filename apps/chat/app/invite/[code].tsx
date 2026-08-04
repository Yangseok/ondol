/**
 * 초대 링크 미리보기 → 참여 (§11-5) — 딥링크 `ondolchat://invite/{code}` 의 도착지.
 *
 * **내용은 보여주지 않는다.** 대화명과 인원수까지가 한계다 — 링크를 주운 사람에게 대화를
 * 보여주면, 링크 유출이 곧 열람이 된다. 서버도 그만큼만 준다(로그인 없이 조회 가능한 이유).
 *
 * 만료·폐기·상한 초과는 **서버가 판정해서** `usable` 로 준다. 화면이 다시 계산하지 않는다 —
 * 두 곳에서 판정하면 언젠가 답이 갈린다.
 *
 * 비로그인 상태로 이 링크를 열면 인증 게이트가 로그인 화면으로 보낸다 — 로그인이 끝나면
 * 다시 여기로 돌아온다(딥링크 × 인증 게이트, D-216). 그 복귀 처리는 이 화면이 몰라도 된다 —
 * `app/_layout.tsx::useAuthGate`가 경로 하나만 기억했다가 로그인 성공 시 되돌리는 일반
 * 메커니즘이라, 초대뿐 아니라 어떤 딥링크로 들어와도 같은 방식으로 복귀한다.
 */
import { useLocalSearchParams, useRouter } from 'expo-router';
import { View } from 'react-native';

import { Body, Button, Muted, Screen, Title } from '../../src/ui';
import { useAcceptInvite, useInvitePreview } from '../../src/hooks/invites';
import { useT } from '../../src/i18n';

export default function InvitePreviewScreen() {
  const t = useT();
  const router = useRouter();
  const { code } = useLocalSearchParams<{ code: string }>();
  const { data, isLoading, isError } = useInvitePreview(code ?? '');
  const accept = useAcceptInvite();

  if (isLoading) {
    return (
      <Screen>
        <View className="flex-1 items-center justify-center">
          <Muted>{t('list.loading')}</Muted>
        </View>
      </Screen>
    );
  }

  if (isError || !data) {
    return (
      <Screen>
        <View className="flex-1 items-center justify-center gap-3 px-8">
          <Body className="text-center">{t('invite.not_found')}</Body>
          <Button label={t('common.back')} variant="ghost" onPress={() => router.replace('/(tabs)')} />
        </View>
      </Screen>
    );
  }

  return (
    <Screen>
      <View className="flex-1 justify-center gap-3 px-8">
        <Muted>{t('invite.preview_title')}</Muted>
        <Title className="text-2xl">{data.conversation_title}</Title>
        <Body>{t('invite.preview_members', { n: data.participant_count })}</Body>

        {data.usable ? (
          <Button
            label={t('invite.join')}
            className="mt-3"
            disabled={accept.isPending}
            onPress={() =>
              accept.mutate(data.code, {
                // 들어간 대화로 **갈아탄다**(replace) — 뒤로가기가 초대 화면으로 돌아오면
                // 이미 참여한 링크를 다시 수락하려는 화면이 나온다.
                onSuccess: (conversationId) => router.replace(`/chat/${conversationId}`),
              })
            }
          />
        ) : (
          <Body className="mt-3 text-red-600 dark:text-red-400">{t('invite.unusable')}</Body>
        )}
      </View>
    </Screen>
  );
}
