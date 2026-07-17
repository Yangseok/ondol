import type { HTMLAttributes } from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "../lib/cn";

export const badgeVariants = cva(
  "inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-xs font-semibold leading-5 whitespace-nowrap",
  {
    variants: {
      variant: {
        default: "bg-primary text-white",
        soft: "bg-primary-soft text-primary-dark",
        outline: "border border-line text-muted",
        hot: "bg-hot/10 text-hot",
        success: "bg-emerald-100 text-emerald-700",
        muted: "bg-black/5 text-muted",
      },
    },
    defaultVariants: { variant: "soft" },
  },
);

export interface BadgeProps
  extends HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof badgeVariants> {}

export function Badge({ className, variant, ...props }: BadgeProps) {
  return <span className={cn(badgeVariants({ variant }), className)} {...props} />;
}
