/**
 * 오프라인 전송 큐 (§11-4 2-8) — 네트워크 실패로 못 보낸 메시지를 **화면에 남겨** 재전송할
 * 수 있게 한다. 실패한 메시지 자체(낙관적 자리)는 React Query 캐시(`messages(id)`)에
 * 그대로 남아 있다 — 이 스토어는 "그중 어느 것이 실패했는가"만 `client_message_id` 로
 * 추적한다(D-137 §2: 서버 데이터는 React Query, 화면 전용 상태만 여기).
 *
 * **일부러 영속시키지 않는다.** 앱이 완전히 종료되면 이 목록도 사라진다 — 웹의 세션 토큰이
 * 새로고침에서 살아남지 못하는 것과 같은 트레이드오프다(D-209: "화면 확인용 전제였지
 * 영속을 약속한 적이 없다"). 백그라운드 전환·화면 이동 사이에는 살아남으므로 흔한
 * 오프라인 시나리오(터널 진입 등)는 이걸로 충분하고, 완전 종료까지 버티려면 별도 로컬
 * 저장소가 필요해 이번 스코프 밖으로 남긴다.
 */
import { create } from 'zustand';

interface FailedSend {
  conversationId: number;
  content: string;
}

interface OfflineQueueState {
  byClientMessageId: Record<string, FailedSend>;
  markFailed: (clientMessageId: string, entry: FailedSend) => void;
  clearFailed: (clientMessageId: string) => void;
}

export const useOfflineQueue = create<OfflineQueueState>((set) => ({
  byClientMessageId: {},
  markFailed: (clientMessageId, entry) =>
    set((s) => ({ byClientMessageId: { ...s.byClientMessageId, [clientMessageId]: entry } })),
  clearFailed: (clientMessageId) =>
    set((s) => {
      const { [clientMessageId]: _removed, ...rest } = s.byClientMessageId;
      return { byClientMessageId: rest };
    }),
}));
