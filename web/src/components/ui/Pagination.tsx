import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Previous / page-count / next footer shared by paginated lists and tables.
 *  `page` is 1-based for display; callers convert from their own cursor. */
export function Pagination({
  page,
  totalPages,
  onPrevious,
  onNext,
  className,
}: {
  page: number;
  totalPages: number;
  onPrevious: () => void;
  onNext: () => void;
  className?: string;
}) {
  if (totalPages <= 1) return null;
  return (
    <nav
      aria-label={strings.common.pagination.label}
      className={cn(
        "flex items-center justify-between gap-3 border-t border-outline-variant/20 pt-4",
        className ?? "mt-4",
      )}
    >
      <Button variant="outline" size="sm" disabled={page <= 1} onClick={onPrevious}>
        {strings.common.pagination.previous}
      </Button>
      <span className="text-xs text-on-surface-variant">
        {strings.common.pagination.pageLabel(page, totalPages)}
      </span>
      <Button
        variant="outline"
        size="sm"
        disabled={page >= totalPages}
        onClick={onNext}
      >
        {strings.common.pagination.next}
      </Button>
    </nav>
  );
}
