import { Loader2 } from "lucide-react";
import { useEffect, useRef } from "react";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";

export interface LoadMoreButtonProps {
  /** Includes background refreshes, which must not race an append. */
  loading?: boolean;
  recovery?: boolean | "refresh";
  onLoadMore: () => void;
}

/** Leave the button in the tab order. Re-observe after each append so a short
 * viewport can fill without requiring an artificial scroll gesture. */
export function LoadMoreButton({ loading = false, recovery = false, onLoadMore }: LoadMoreButtonProps) {
  const footer = useRef<HTMLDivElement>(null);
  const manual = recovery || typeof IntersectionObserver === "undefined";
  useEffect(() => {
    const node = footer.current;
    if (!node || loading || manual) return;
    let active = true;
    const observer = new IntersectionObserver((entries) => {
      if (active && entries.some((entry) => entry.isIntersecting)) {
        active = false;
        onLoadMore();
      }
    });
    observer.observe(node);
    return () => {
      active = false;
      observer.disconnect();
    };
  }, [loading, manual, onLoadMore]);

  return (
    <div ref={footer} className="flex min-h-6 flex-col items-center gap-2">
      <span role="status" className="flex items-center gap-2 text-sm text-on-surface-variant">
        {loading && <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />}
        {loading ? strings.common.loading : recovery ? strings.pagination.pageInterrupted : null}
      </span>
      <Button
        className={manual && !loading ? undefined : "sr-only focus:not-sr-only"}
        variant="outline"
        onClick={onLoadMore}
        disabled={loading}
      >
        {recovery === "refresh" ? strings.error.retry : strings.pagination.loadMore}
      </Button>
    </div>
  );
}
