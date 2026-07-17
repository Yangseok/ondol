import type { ReactNode } from "react";

/** 백엔드 미기동 등 데이터 로드 실패 안내 — 전 유형 공통 형태 */
export function ErrorNote({ children, detail }: { children: ReactNode; detail?: unknown }) {
  return (
    <div className="rounded-card border border-line bg-paper p-6 text-muted">
      {children}
      {detail !== undefined && (
        <>
          <br />
          <small className="text-xs opacity-80">{String(detail)}</small>
        </>
      )}
    </div>
  );
}
