/**
 * 시각 표시 (D-006 과 같은 방침) — 서버는 UTC ISO8601 로 주고, 표시는 기기 시간대로 한다.
 * 라이브러리 없이 `Intl` 로 처리한다(dayjs 를 하나 더 들이지 않는다).
 */
import type { Lang } from '../i18n';

const LOCALE: Record<Lang, string> = { ko: 'ko-KR', en: 'en-US', ja: 'ja-JP' };

function sameDay(a: Date, b: Date): boolean {
  return (
    a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate()
  );
}

/** 목록용 — 오늘이면 시각, 그 전이면 날짜. */
export function listStamp(iso: string, lang: Lang): string {
  const d = new Date(iso);
  const now = new Date();
  if (sameDay(d, now)) {
    return d.toLocaleTimeString(LOCALE[lang], { hour: '2-digit', minute: '2-digit' });
  }
  return d.toLocaleDateString(LOCALE[lang], { month: 'numeric', day: 'numeric' });
}

/** 말풍선용 — 시:분. */
export function timeStamp(iso: string, lang: Lang): string {
  return new Date(iso).toLocaleTimeString(LOCALE[lang], { hour: '2-digit', minute: '2-digit' });
}

/** 날짜 구분선용 — "오늘"은 화면이 번역 문구로 대체한다. */
export function dayKey(iso: string): string {
  return new Date(iso).toISOString().slice(0, 10);
}

export function dayLabel(iso: string, lang: Lang): string {
  return new Date(iso).toLocaleDateString(LOCALE[lang], {
    year: 'numeric',
    month: 'long',
    day: 'numeric',
  });
}

export function isToday(iso: string): boolean {
  return sameDay(new Date(iso), new Date());
}
