import type { AnchorHTMLAttributes } from "react";
import { cva, type VariantProps } from "class-variance-authority";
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
    VariantProps<typeof buttonVariants> {}

/** 데모 프런트는 내비게이션 중심이라 앵커 기반 버튼으로 통일 */
export function Button({ className, variant, size, ...props }: ButtonLinkProps) {
  return <a className={cn(buttonVariants({ variant, size }), className)} {...props} />;
}
