/**
 * 캐시 무효화 한 곳 (D-188) — **inactive 쿼리도 다시 가져온다**.
 *
 * `invalidateQueries` 의 기본값은 `refetchType: 'active'` 다: 지금 화면에 떠 있는 쿼리만
 * 다시 가져오고, 나머지는 "낡음" 표시만 붙인다. 웹에서는 탭 화면이 계속 살아 있어 문제가 없지만
 * **네이티브에서는 스택이 위로 올라가면 아래 화면이 freeze 된다** — 쿼리가 inactive 가 되고,
 * 돌아와도 화면이 unmount 된 적이 없어 `refetchOnMount` 가 걸리지 않는다.
 * 결과: 대화 정보에서 제목을 바꾸고 목록으로 나가면 **옛 제목이 그대로 보인다.**
 *
 * 서버를 붙여도 달라지지 않는다 — 캐시가 다시 묻지 않는 것이 원인이기 때문이다.
 *
 * 그래서 이 앱의 무효화는 전부 여기를 지난다. 목록이 클 때 과한 재조회가 걱정될 수 있지만,
 * 무효화는 **사용자가 무언가를 바꾼 직후에만** 일어나므로 빈도가 낮다 —
 * 틀린 화면을 보여주는 비용이 훨씬 크다.
 */
import { useQueryClient } from '@tanstack/react-query';

export function useInvalidate() {
  const qc = useQueryClient();
  return (...queryKeys: readonly (readonly unknown[])[]) => {
    for (const queryKey of queryKeys) {
      qc.invalidateQueries({ queryKey, refetchType: 'all' });
    }
  };
}
