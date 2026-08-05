/**
 * 앱 UI 프리미티브 (D-170) — nativewind 로 스타일을 준 최소 부품 모음.
 *
 * gluestack-ui v2 를 쓰기로 했었지만(D-137 #3) 그 라이브러리는 CLI 가 컴포넌트를 프로젝트에
 * 복사해 넣는 방식이라, 화면부터 보려는 지금 단계에서는 설치 자체가 관문이 된다.
 * 여기 있는 것은 전부 **얇은 래퍼**라 나중에 gluestack 컴포넌트로 갈아끼울 때
 * 화면 코드는 그대로 두고 이 파일만 바꾸면 된다.
 */
import { useState } from 'react';
import { Image, Modal, Pressable, Text, TextInput, View } from 'react-native';
import type { PressableProps, TextInputProps, TextProps, ViewProps } from 'react-native';

import { absoluteUrl } from '../config';

export function Screen({ className = '', ...props }: ViewProps & { className?: string }) {
  return <View className={`flex-1 bg-white dark:bg-neutral-950 ${className}`} {...props} />;
}

/** 텍스트 3종은 RN `Text` 의 속성(numberOfLines·접근성 등)을 그대로 통과시킨다. */
type TypographyProps = TextProps & { className?: string };

export function Title({ className = '', ...props }: TypographyProps) {
  return <Text className={`text-xl font-bold text-neutral-900 dark:text-neutral-50 ${className}`} {...props} />;
}

export function Body({ className = '', ...props }: TypographyProps) {
  return <Text className={`text-base text-neutral-700 dark:text-neutral-300 ${className}`} {...props} />;
}

export function Muted({ className = '', ...props }: TypographyProps) {
  return <Text className={`text-sm text-neutral-500 dark:text-neutral-400 ${className}`} {...props} />;
}

export function Button({
  label,
  variant = 'primary',
  disabled,
  className = '',
  ...props
}: PressableProps & { label: string; variant?: 'primary' | 'ghost' | 'danger'; className?: string }) {
  const tone =
    variant === 'primary'
      ? 'bg-brand active:bg-brand-ink'
      : variant === 'danger'
        ? 'bg-red-50 active:bg-red-100 dark:bg-red-950'
        : 'bg-neutral-100 active:bg-neutral-200 dark:bg-neutral-800';
  const text =
    variant === 'primary'
      ? 'text-white'
      : variant === 'danger'
        ? 'text-red-600 dark:text-red-400'
        : 'text-neutral-800 dark:text-neutral-100';
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled: !!disabled }}
      disabled={disabled}
      className={`rounded-xl px-4 py-3 ${tone} ${disabled ? 'opacity-40' : ''} ${className}`}
      {...props}
    >
      <Text className={`text-center text-base font-semibold ${text}`}>{label}</Text>
    </Pressable>
  );
}

export function Field({ className = '', ...props }: TextInputProps & { className?: string }) {
  return (
    <TextInput
      placeholderTextColor="#9ca3af"
      className={`rounded-xl border border-neutral-200 bg-neutral-50 px-4 py-3 text-base text-neutral-900 dark:border-neutral-800 dark:bg-neutral-900 dark:text-neutral-50 ${className}`}
      {...props}
    />
  );
}

/**
 * 프로필 이미지, 없으면 이름 첫 글자 (§11-4 2-9).
 *
 * **대체 표시를 두는 이유**: 프로필 사진은 대부분의 회원에게 없다. 빈 자리를 그대로 두면
 * 목록이 정렬을 잃고, 회색 사람 아이콘으로 채우면 전부 같은 얼굴이 되어 오히려 구분이 안 된다.
 * 첫 글자는 **사람마다 다르므로** 사진이 없어도 줄을 식별할 수 있다.
 *
 * `uri` 는 서버가 준 값을 그대로 넘긴다 — 상대 경로 해석은 `absoluteUrl` 이 한다.
 * 이미지 로드가 실패하면 첫 글자로 되돌아간다: 깨진 이미지 아이콘은 정보가 아니다.
 *
 * **실패는 "이 주소가 실패했다"로 기억한다** — `boolean` 으로 두면 한 번 실패한 컴포넌트가
 * 사진을 바꿔도 영영 첫 글자만 그린다(uri 가 바뀌어도 상태는 그대로이므로). 아바타 교체 시
 * 옛 파일을 지우기 때문에(D-212) 캐시에 남은 옛 주소가 404 가 되는 일이 실제로 자주 있고,
 * 그러면 새 사진이 와도 안 보이다가 **앱을 껐다 켜야**(=언마운트) 돌아왔다.
 */
export function Avatar({ name, uri, size = 44 }: { name: string; uri?: string; size?: number }) {
  const [failedUri, setFailedUri] = useState<string | null>(null);
  const initial = name.trim().charAt(0) || '?';
  const src = (uri ?? '').trim();

  if (src.length > 0 && failedUri !== src) {
    return (
      <Image
        accessibilityLabel={name}
        source={{ uri: absoluteUrl(src) }}
        onError={() => setFailedUri(src)}
        style={{ width: size, height: size, borderRadius: size / 2 }}
        className="bg-brand-soft dark:bg-brand-ink"
      />
    );
  }

  return (
    <View
      style={{ width: size, height: size, borderRadius: size / 2 }}
      className="items-center justify-center bg-brand-soft dark:bg-brand-ink"
    >
      <Text className="text-base font-bold text-brand-ink dark:text-white">{initial}</Text>
    </View>
  );
}

/** 안읽음 배지 — 0이면 아무것도 그리지 않는다. */
export function UnreadBadge({ count }: { count: number }) {
  if (count <= 0) return null;
  return (
    <View className="min-w-[22px] items-center rounded-full bg-brand px-2 py-0.5">
      <Text className="text-xs font-bold text-white">{count > 99 ? '99+' : count}</Text>
    </View>
  );
}

export function Divider() {
  return <View className="h-px bg-neutral-100 dark:bg-neutral-800" />;
}

export function EmptyState({ title, body }: { title: string; body?: string }) {
  return (
    <View className="flex-1 items-center justify-center gap-2 px-10">
      <Title className="text-center">{title}</Title>
      {body ? <Muted className="text-center">{body}</Muted> : null}
    </View>
  );
}

/**
 * 오류 배너 — 폼 위에 붙는 한 줄. 문구는 화면이 i18n 에서 가져와 넘긴다.
 *
 * 필드 옆이 아니라 폼 **위**에 두는 이유: 로그인 실패는 "어느 칸이 틀렸는지" 알려주지 않는다
 * (아이디 오류와 비밀번호 오류를 구분하지 않는 것이 §11-1 의 규칙이다).
 */
export function ErrorBanner({ message }: { message: string | null }) {
  if (!message) return null;
  return (
    <View
      accessibilityRole="alert"
      className="rounded-xl border border-red-200 bg-red-50 px-4 py-3 dark:border-red-900 dark:bg-red-950"
    >
      <Text className="text-sm text-red-700 dark:text-red-300">{message}</Text>
    </View>
  );
}

/** 좌우 선 사이에 글자를 두는 구분선 — "또는" 처럼 짧은 말에 쓴다. */
export function LabeledDivider({ label }: { label: string }) {
  return (
    <View className="my-1 flex-row items-center gap-3">
      <View className="h-px flex-1 bg-neutral-200 dark:bg-neutral-800" />
      <Text className="text-xs text-neutral-400">{label}</Text>
      <View className="h-px flex-1 bg-neutral-200 dark:bg-neutral-800" />
    </View>
  );
}

/**
 * 소셜 로그인 버튼 — 제공자마다 **브랜드 색이 규정**이라 `Button` 의 변형으로 두지 않았다.
 *
 * Apple 만은 여기 없다: 자체 디자인 가이드(모양·문구·색)를 따라야 하고 임의 스타일은
 * 리젝 사유라, 실연동 시점(M9)에 `expo-apple-authentication` 의 **네이티브 버튼**을 쓴다.
 * M7 에서는 그 자리를 같은 크기의 검은 버튼으로 잡아 둔다 (§11-1).
 */
export function SocialButton({
  label,
  brand,
  onPress,
  disabled,
}: {
  label: string;
  brand: 'apple' | 'kakao' | 'naver' | 'google';
  onPress?: () => void;
  disabled?: boolean;
}) {
  const tone = {
    apple: 'bg-black',
    kakao: 'bg-[#FEE500]',
    naver: 'bg-[#03C75A]',
    google: 'border border-neutral-300 bg-white dark:border-neutral-700 dark:bg-neutral-900',
  }[brand];
  const text = {
    apple: 'text-white',
    kakao: 'text-[#191600]',
    naver: 'text-white',
    google: 'text-neutral-800 dark:text-neutral-100',
  }[brand];
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled: !!disabled }}
      disabled={disabled}
      onPress={onPress}
      className={`rounded-xl px-4 py-3 active:opacity-80 ${tone} ${disabled ? 'opacity-40' : ''}`}
    >
      <Text className={`text-center text-base font-semibold ${text}`}>{label}</Text>
    </Pressable>
  );
}

/** 글자만 있는 링크 — 웹으로 보내는 자리(회원가입·비밀번호 찾기)에 쓴다. */
export function LinkText({ label, onPress }: { label: string; onPress: () => void }) {
  return (
    <Pressable accessibilityRole="link" onPress={onPress} hitSlop={8}>
      <Text className="text-sm font-medium text-brand">{label}</Text>
    </Pressable>
  );
}

/**
 * 바텀 시트 — 화면 아래에서 올라오는 선택지 묶음.
 *
 * `ActionSheetIOS` 를 쓰지 않는 이유: **iOS 전용**이라 Android·웹에서 아무것도 뜨지 않는다.
 * `Alert` 는 세 개까지가 한계이고 파괴적 동작을 시각적으로 구분하기 어렵다.
 * 여기서는 `Modal` 하나로 세 플랫폼에서 같은 화면을 그린다 — 네이티브 모듈이 필요 없다.
 *
 * 배경을 누르면 닫힌다. **닫기는 항상 취소여야 한다** — 실수로 배경을 눌렀는데 무언가
 * 실행되면 신고·차단 같은 되돌리기 어려운 동작에서 사고가 난다.
 */
export function Sheet({
  visible,
  onClose,
  title,
  children,
}: {
  visible: boolean;
  onClose: () => void;
  title?: string;
  children: React.ReactNode;
}) {
  return (
    <Modal visible={visible} transparent animationType="slide" onRequestClose={onClose}>
      {/* accessibilityRole="button" 을 주지 않는다 — 웹에서 <button> 으로 렌더되는데, 안쪽에
          진짜 버튼(Button/SheetItem)이 있으면 <button> 안에 <button> 이 되어 하이드레이션
          경고가 난다("In HTML, <button> cannot be a descendant of <button>", D-221에서 발견). */}
      <Pressable className="flex-1 justify-end bg-black/40" onPress={onClose}>
        {/* 안쪽을 눌렀을 때 닫히지 않도록 이벤트를 여기서 멈춘다. */}
        <Pressable
          className="gap-1 rounded-t-3xl bg-white px-4 pb-8 pt-4 dark:bg-neutral-900"
          onPress={(e) => e.stopPropagation()}
        >
          {title ? <Muted className="mb-1 px-2">{title}</Muted> : null}
          {children}
        </Pressable>
      </Pressable>
    </Modal>
  );
}

/** 시트 안의 한 줄 — 파괴적 동작은 붉게, 나머지는 기본색. */
export function SheetItem({
  label,
  onPress,
  destructive,
  disabled,
}: {
  label: string;
  onPress: () => void;
  destructive?: boolean;
  disabled?: boolean;
}) {
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled: !!disabled }}
      disabled={disabled}
      onPress={onPress}
      className={`rounded-xl px-4 py-3 active:bg-neutral-100 dark:active:bg-neutral-800 ${
        disabled ? 'opacity-40' : ''
      }`}
    >
      <Text
        className={`text-base font-medium ${
          destructive ? 'text-red-600 dark:text-red-400' : 'text-neutral-900 dark:text-neutral-50'
        }`}
      >
        {label}
      </Text>
    </Pressable>
  );
}

/**
 * 확인 시트 — 되돌리기 어려운 동작 앞에 세우는 물음 (D-186).
 *
 * `Alert.alert` 을 쓰지 않는다: **react-native-web 에서 아무 일도 일어나지 않는다.**
 * 네이티브에서는 뜨고 웹에서는 조용히 사라지므로, 웹으로 화면을 검토하면 "확인 없이
 * 바로 실행되는" 것처럼 보이고 실제로는 **아무것도 실행되지 않는다** — 둘 다 사실이 아니다.
 * 세 플랫폼에서 같은 화면을 그리는 [`Sheet`] 위에 세운다.
 */
export function ConfirmSheet({
  visible,
  title,
  message,
  confirmLabel,
  cancelLabel,
  destructive,
  onConfirm,
  onCancel,
}: {
  visible: boolean;
  title: string;
  message: string;
  confirmLabel: string;
  cancelLabel: string;
  destructive?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  return (
    <Sheet visible={visible} onClose={onCancel} title={title}>
      <Body className="px-4 pb-3 pt-1">{message}</Body>
      <SheetItem label={confirmLabel} destructive={destructive} onPress={onConfirm} />
      <SheetItem label={cancelLabel} onPress={onCancel} />
    </Sheet>
  );
}
