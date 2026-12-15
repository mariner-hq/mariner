import type { ReactNode } from "react";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { cn } from "@/lib/utils";

export interface EmptyStateProps {
  /** For empty routes that have no toolbar to carry their page heading. */
  pageTitle?: string;
  title: string;
  body?: string;
  action?: ReactNode;
  className?: string;
}

/** The one empty-state treatment (mark + headline + action) used everywhere, so
 *  empty and "not available" states differ only in copy. */
export function EmptyState({ pageTitle, title, body, action, className }: EmptyStateProps) {
  const content = (
    <div
      className={cn(
        "empty-harbor flex min-h-80 flex-col items-center justify-center gap-5 px-6 py-12 text-center",
        className,
      )}
    >
      <div className="grid size-24 place-items-center rounded-full bg-surface-container/70">
        <MarinerMark size={88} aria-hidden="true" />
      </div>
      <div className="space-y-1.5">
        <h3 className="text-headline-md font-semibold tracking-tight text-on-surface">{title}</h3>
        {body && <p className="mx-auto max-w-md text-balance text-body-lg text-on-surface-variant">{body}</p>}
      </div>
      {action}
    </div>
  );
  if (!pageTitle) return content;
  return (
    <div className="py-4">
      <h1 className="browse-title text-on-surface">{pageTitle}</h1>
      {content}
    </div>
  );
}
