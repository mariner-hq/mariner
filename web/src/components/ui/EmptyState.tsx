import type { ReactNode } from "react";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { cn } from "@/lib/utils";

export interface EmptyStateProps {
  title: string;
  body?: string;
  action?: ReactNode;
  className?: string;
}

/** The one empty-state treatment (mark + headline + action) used everywhere, so
 *  empty and "not available" states differ only in copy. */
export function EmptyState({ title, body, action, className }: EmptyStateProps) {
  return (
    <div
      className={cn(
        "flex min-h-64 flex-col items-center justify-center gap-4 px-4 py-16 text-center",
        className,
      )}
    >
      <div className="flex h-24 w-24 items-center justify-center rounded-full border border-outline-variant/40 bg-surface-container">
        <MarinerMark size={72} aria-hidden="true" />
      </div>
      <div className="space-y-1.5">
        <h3 className="text-headline-md font-headline-md text-on-surface">{title}</h3>
        {body && <p className="mx-auto max-w-md text-body-md text-on-surface-variant">{body}</p>}
      </div>
      {action}
    </div>
  );
}
