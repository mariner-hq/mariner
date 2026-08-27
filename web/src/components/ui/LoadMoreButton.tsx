import { Loader2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";

export interface LoadMoreButtonProps {
  /** True while the next page is fetching — disables the button and shows a
   *  spinner (the hook's `isFetching`, not `isLoading`, which also flips on
   *  the initial skeleton). */
  loading?: boolean;
  onLoadMore: () => void;
}

/** The shared "Load more" affordance for every paginated grid. Disabled with
 *  a spinner while the next page fetches, so the click gives visible feedback
 *  and a repeat click can't double-advance the offset. */
export function LoadMoreButton({ loading = false, onLoadMore }: LoadMoreButtonProps) {
  return (
    <Button variant="outline" onClick={onLoadMore} disabled={loading}>
      {loading && <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />}
      {strings.library.loadMore}
    </Button>
  );
}
