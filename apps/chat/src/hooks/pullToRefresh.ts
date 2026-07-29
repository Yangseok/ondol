/**
 * 당겨서 새로고침 (D-189) — **사용자가 당겼을 때만** 스피너를 보인다.
 *
 * React Query 의 `isRefetching` 을 `RefreshControl` 에 그대로 물리면, 배경 재조회
 * (무효화, D-188)에도 스피너가 뜬다. 그 자체로도 산만하지만 iOS 에서는 더 나쁘다:
 * **화면이 뜨는 순간 `refreshing=true` 로 붙은 `UIRefreshControl` 은 사라지지 않는다.**
 * 사용자가 한 번 당겨 줘야 정상으로 돌아온다 — 실제로 그 증상이 났다.
 *
 * 그래서 두 가지를 나눈다:
 *   - **배경 재조회**: 화면에 아무 표시도 하지 않는다(값이 조용히 최신이 된다)
 *   - **사용자가 당김**: 그 동작에 대한 응답으로만 스피너를 돌린다
 *
 * 웹에서는 재현되지 않는다(RefreshControl 이 사실상 없다) — 실기기에서만 드러나는 종류다.
 */
import { useCallback, useState } from 'react';

export function usePullToRefresh(refetch: () => Promise<unknown>) {
  const [refreshing, setRefreshing] = useState(false);
  const onRefresh = useCallback(async () => {
    setRefreshing(true);
    try {
      await refetch();
    } finally {
      // 실패해도 반드시 내린다 — 스피너가 남으면 화면이 멈춘 것처럼 보인다.
      setRefreshing(false);
    }
  }, [refetch]);
  return { refreshing, onRefresh };
}
