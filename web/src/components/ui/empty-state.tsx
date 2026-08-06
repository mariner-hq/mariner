import type { ReactNode } from "react";
import { WavePattern } from "@/components/wave-pattern";
import { cn } from "@/lib/utils";

export interface EmptyStateProps {
  title: string;
  body?: string;
  action?: ReactNode;
  className?: string;
}

/** Illustrated empty state — wave motif + headline + one action (§10). */
export function EmptyState({ title, body, action, className }: EmptyStateProps) {
  return (
    <div className={cn("flex flex-col items-center gap-4 py-16 text-center", className)}>
      <div className="flex h-24 w-24 items-center justify-center rounded-full border border-outline-variant/40 bg-surface-container">
        <WavePattern className="h-14 w-14 text-accent-sea-glass" />
      </div>
      <div className="space-y-1.5">
        <h3 className="text-headline-md font-headline-md text-on-surface">{title}</h3>
        {body && <p className="mx-auto max-w-md text-body-md text-on-surface-variant">{body}</p>}
      </div>
      {action}
    </div>
  );
}
