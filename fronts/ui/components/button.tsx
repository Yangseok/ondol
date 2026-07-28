import type { AnchorHTMLAttributes } from "react";
import { cva, type VariantProps } from "class-variance-authority";
import type * as React from "react";
import { cn } from "../lib/cn";

export const buttonVariants = cva(
  "inline-flex items-center justify-center gap-2 font-bold transition-colors focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-primary",
  {
    variants: {
      variant: {
        default: "bg-primary text-white hover:bg-primary-dark",
        outline: "border border-line bg-paper text-ink hover:border-primary hover:text-primary",
        ghost: "text-muted hover:text-primary",
      },
      size: {
        sm: "rounded-full px-3.5 py-1.5 text-xs",
        md: "rounded-xl px-5 py-2.5 text-sm",
        lg: "rounded-xl px-7 py-3.5 text-base",
      },
    },
    defaultVariants: { variant: "default", size: "md" },
  },
);

export interface ButtonLinkProps
  extends AnchorHTMLAttributes<HTMLAnchorElement>,
    VariantProps<typeof buttonVariants> {
  /** 스크린리더가 읽을 내용 — 비우면 링크의 목적지를 알 수 없다 */
  children: React.ReactNode;
}

/**
 * 데모 프런트는 내비게이션 중심이라 앵커 기반 버튼으로 통일.
 *
 * `children` 을 **필수**로 받는다 (D-166) — 내용 없는 앵커는 스크린리더가 읽을 것이 없어
 * 링크의 존재만 알리고 목적지를 알리지 못한다(jsx-a11y/anchor-has-content).
 * 아이콘만 넣고 싶으면 `aria-label` 을 함께 주도록 타입이 강제한다.
 * 이 컴포넌트는 **10벌 전부가 쓴다** — 여기 한 곳이 곧 모든 앱의 링크 접근성이다.
 */
export function Button({ className, variant, size, children, ...props }: ButtonLinkProps) {
  return (
    <a className={cn(buttonVariants({ variant, size }), className)} {...props}>
      {children}
    </a>
  );
}
