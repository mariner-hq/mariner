import { Loader2 } from "lucide-react";
import { useEffect, useLayoutEffect, useRef } from "react";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";

const controls = "a[href],button:not(:disabled),[tabindex='0']";

export interface LoadMoreButtonProps {
  /** Includes background refreshes, which must not race an append. */
  loading?: boolean;
  recovery?: boolean | "refresh";
  /** Limit focus transfer to rows when other controls can appear during loading. */
  focusSelector?: string;
  onLoadMore: () => void;
}

/** Leave the button in the tab order. Re-observe after each append so a short
 * viewport can fill without requiring an artificial scroll gesture. */
export function LoadMoreButton({ loading = false, recovery = false, focusSelector = controls, onLoadMore }: LoadMoreButtonProps) {
  const footer = useRef<HTMLDivElement>(null);
  const before = useRef<Set<Element> | null>(null);
  useLayoutEffect(() => {
    const node = footer.current;
    return () => {
      const parent = node?.parentElement;
      const previous = before.current;
      if (!parent || !previous || !node.contains(document.activeElement)) return;
      // React may insert the last rows after deleting the footer. Never take
      // focus from another control, or follow a discarded list across routes.
      queueMicrotask(() => {
        if (!parent.isConnected || document.activeElement !== document.body) return;
        const candidates = Array.from(parent.querySelectorAll<HTMLElement>(focusSelector));
        (candidates.find(element => !previous.has(element)) ?? candidates.at(-1))?.focus();
      });
    };
  }, [focusSelector]);
  const manual = recovery || typeof IntersectionObserver === "undefined";
  useEffect(() => {
    const node = footer.current;
    if (!node || loading || manual) return;
    let active = true;
    const observer = new IntersectionObserver((entries) => {
      if (active && entries.some((entry) => entry.isIntersecting)) {
        active = false;
        before.current = null;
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
        onClick={event => {
          if (loading) return;
          const parent = footer.current?.parentElement;
          before.current = parent && event.currentTarget === document.activeElement
            ? new Set(parent.querySelectorAll(focusSelector)) : null;
          onLoadMore();
        }}
        aria-disabled={loading}
        aria-busy={loading}
      >
        {recovery === "refresh" ? strings.error.retry : strings.pagination.loadMore}
      </Button>
    </div>
  );
}
