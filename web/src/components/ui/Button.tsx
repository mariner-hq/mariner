/* eslint-disable react-refresh/only-export-components -- buttonVariants (a cva
   const) and Button share this file, by design (shadcn/ui convention). */
import * as React from "react";
import { Slot } from "@radix-ui/react-slot";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "@/lib/utils";

const buttonVariants = cva(
  "inline-flex items-center justify-center gap-2 whitespace-nowrap rounded-xl text-sm font-semibold transition-colors duration-150 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50",
  {
    variants: {
      variant: {
        default: "bg-primary text-primary-foreground hover:bg-primary/90",
        accent: "bg-accent-sea-glass text-on-primary hover:bg-accent-sea-glass/90 focus-visible:ring-offset-2 focus-visible:ring-offset-surface motion-allowed:active:scale-95",
        // Light pill for CTAs on artwork; inverse-surface exists for that.
        inverse: "bg-inverse-surface text-inverse-on-surface hover:bg-inverse-surface/90 motion-allowed:active:scale-95",
        outline: "border chrome-border bg-surface-container/85 text-on-surface hover:bg-surface-container-highest",
        ghost: "text-on-surface-variant hover:bg-surface-container hover:text-on-surface",
        destructive: "bg-destructive text-destructive-foreground hover:bg-destructive/90",
      },
      size: {
        default: "min-h-11 px-5 py-2.5",
        sm: "min-h-9 rounded-lg px-3 text-sm",
        lg: "min-h-12 px-7 text-base",
        icon: "size-11 rounded-full",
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
      <Comp data-size={size} className={cn(buttonVariants({ variant, size, className }))} ref={ref} {...props} />
    );
  },
);
Button.displayName = "Button";

export { Button, buttonVariants };
