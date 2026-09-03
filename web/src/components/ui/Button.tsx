/* eslint-disable react-refresh/only-export-components -- buttonVariants (a cva
   const) and Button share this file, by design (shadcn/ui convention). */
import * as React from "react";
import { Slot } from "@radix-ui/react-slot";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "@/lib/utils";

const buttonVariants = cva(
  "inline-flex items-center justify-center gap-2 whitespace-nowrap rounded-md text-sm font-medium transition-all duration-200 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50",
  {
    variants: {
      variant: {
        // M3 filled (primary periwinkle). Matches the screen exports.
        default: "bg-primary text-primary-foreground hover:bg-primary/90",
        // Brand action button — the screen exports' primary CTA color.
        accent: "bg-accent-sea-glass text-on-primary hover:bg-accent-sea-glass/90 active:scale-95",
        // Light pill for CTAs sitting on artwork (hero play) — the inverse-
        // surface tokens exist exactly for emphasis against imagery.
        inverse: "bg-inverse-surface text-inverse-on-surface hover:bg-inverse-surface/90 active:scale-95",
        outline: "border border-outline-variant bg-background text-on-surface hover:bg-surface-container",
        ghost: "text-on-surface-variant hover:bg-surface-container hover:text-on-surface",
        destructive: "bg-destructive text-destructive-foreground hover:bg-destructive/90",
      },
      size: {
        default: "h-9 px-4 py-2",
        sm: "h-8 rounded-md px-3 text-xs",
        lg: "h-10 rounded-md px-8",
        icon: "h-9 w-9",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  },
);

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {
  asChild?: boolean;
}

const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, asChild = false, ...props }, ref) => {
    const Comp = asChild ? Slot : "button";
    return (
      <Comp className={cn(buttonVariants({ variant, size, className }))} ref={ref} {...props} />
    );
  },
);
Button.displayName = "Button";

export { Button, buttonVariants };
