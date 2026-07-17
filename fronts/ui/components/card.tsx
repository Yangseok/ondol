import type { HTMLAttributes } from "react";
import { cn } from "../lib/cn";

/** 기본 서페이스 카드 — hover 리프트는 사용처에서 hover:shadow-lift 로 */
export function Card({ className, ...props }: HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn("rounded-card border border-line bg-paper shadow-card", className)}
      {...props}
    />
  );
}

export function CardBody({ className, ...props }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("p-4", className)} {...props} />;
}
