import { CircleCheck, RefreshCw, RotateCw } from "lucide-react";
import { formatDateTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** The page's one header action: current health status is the button, and
 *  clicking it refreshes the report and the pending table. */
export function HealthStatusControl({
  summary,
  checkedAt,
  refreshing,
  onRefresh,
}: {
  summary: string;
  checkedAt: number;
  refreshing: boolean;
  onRefresh: () => void;
}) {
  const ok = summary === "ok";
  const checked = checkedAt > 0 ? formatDateTime(checkedAt) : null;

  return (
    <button
      type="button"
      onClick={onRefresh}
      disabled={refreshing}
      title={checked ? `${strings.admin.healthReal.checkedAt} ${checked}` : undefined}
      className={cn(
        "inline-flex items-center gap-2 rounded-full border border-outline-variant bg-surface-container px-3 py-1.5 text-label-md text-on-surface transition-colors hover:bg-surface-container-high disabled:opacity-60",
        ok ? "text-tertiary" : "text-error",
      )}
    >
      {ok ? (
        <CircleCheck className="h-4 w-4 shrink-0" aria-hidden="true" />
      ) : (
        <RotateCw className="h-4 w-4 shrink-0" aria-hidden="true" />
      )}
      <span>{ok ? strings.admin.healthReal.ok : strings.admin.healthReal.attention}</span>
      {checked && (
        <span className="hidden text-xs text-on-surface-variant sm:inline">{checked}</span>
      )}
      <RefreshCw
        className={cn("h-3.5 w-3.5 shrink-0 text-on-surface-variant", refreshing && "animate-spin")}
        aria-hidden="true"
      />
      <span className="sr-only">{strings.admin.healthReal.runCheck}</span>
    </button>
  );
}
