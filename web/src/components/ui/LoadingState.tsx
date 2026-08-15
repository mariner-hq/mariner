import { MarinerSpinner } from "@/components/mariner-logo/MarinerSpinner";
import { cn } from "@/lib/utils";

export interface LoadingStateProps {
  /** Accessible label announced to screen readers and shown as a hint. */
  label?: string;
  className?: string;
  /** Mark size in pixels. */
  size?: number;
}

/** Full-surface loading state — the animated Mariner mark. Use while a query
 *  is pending so the empty state can't flash before the data resolves. */
export function LoadingState({ label, className, size = 160 }: LoadingStateProps) {
  return (
    <div
      role="status"
      className={cn("flex min-h-[calc(100vh-12rem)] flex-col items-center justify-center gap-4 text-center", className)}
    >
      <MarinerSpinner size={size} aria-hidden="true" />
      {label && <p className="text-body-md text-on-surface-variant">{label}</p>}
    </div>
  );
}
