import type { ReactNode } from "react";
import { AlertTriangle } from "lucide-react";
import { cn } from "@/lib/utils";

export interface ErrorStateProps {
  title: string;
  body?: string;
  /** One next step (retry, back, reload…) — design-system.md §10. */
  action?: ReactNode;
  /** Announced on render; pages with a non-urgent inline error may pass "status". */
  role?: "alert" | "status";
  className?: string;
}

/** Content error state (design-system.md §10): a plain sentence plus one next
 *  step — never an error code. Shared so pages don't invent per-page error
 *  UIs during the API swap. */
export function ErrorState({ title, body, action, role = "alert", className }: ErrorStateProps) {
  return (
    <div
      role={role}
      className={cn(
        "flex flex-col items-center justify-center gap-2 rounded-xl border border-error/20 bg-surface-container p-8 text-center",
        className,
      )}
    >
      <AlertTriangle className="h-8 w-8 text-error" aria-hidden="true" />
      <h2 className="text-headline-md font-headline-md text-on-surface">{title}</h2>
      {body && <p className="text-body-md text-on-surface-variant">{body}</p>}
      {action}
    </div>
  );
}
