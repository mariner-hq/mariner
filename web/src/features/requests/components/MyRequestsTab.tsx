import { useEffect, useState } from "react";
import { Search } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Pagination } from "@/components/ui/Pagination";
import { RequestCard } from "@/features/requests/components/RequestCard";
import {
  REQUEST_PAGE_SIZE,
  useMyRequests,
  useWithdrawRequest,
  type MediaRequest,
} from "@/features/requests/hooks/use-requests";
import { strings } from "@/lib/strings";

/** The user's own request inbox (the “My requests” tab). The page number is
 *  owned by the URL; this component only reports intent. */
export function MyRequestsTab({
  page,
  onPageChange,
  onExplore,
}: {
  page: number;
  onPageChange: (page: number) => void;
  onExplore: () => void;
}) {
  const [withdrawTarget, setWithdrawTarget] = useState<MediaRequest | null>(null);
  const [withdrawError, setWithdrawError] = useState(false);
  const [withdrawn, setWithdrawn] = useState(false);
  const { data, isPending, isError, refetch } = useMyRequests(page);
  const withdraw = useWithdrawRequest();

  const total = data?.total ?? 0;
  const totalPages = Math.max(1, Math.ceil(total / REQUEST_PAGE_SIZE));
  const items = data?.items ?? [];

  // A withdraw (here or in another tab via SSE) can shrink the list under the
  // current page; land on the last valid page instead of showing "No requests".
  useEffect(() => {
    if (page > totalPages - 1) onPageChange(totalPages - 1);
  }, [page, totalPages, onPageChange]);

  function goToPage(next: number) {
    setWithdrawn(false);
    onPageChange(next);
  }

  async function confirmWithdraw() {
    if (!withdrawTarget) return;
    setWithdrawError(false);
    try {
      await withdraw.mutateAsync(withdrawTarget.id);
      setWithdrawTarget(null);
      setWithdrawn(true);
    } catch {
      setWithdrawError(true);
    }
  }

  return (
    <div className="space-y-3">
      {withdrawn && (
        <p
          role="status"
          className="rounded-lg border border-accent-sea-glass/30 bg-accent-sea-glass/10 px-4 py-3 text-sm text-on-surface"
        >
          {strings.requests.withdrawn}
        </p>
      )}

      {isPending ? (
        <PageSkeleton shape="list" />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.requests.retry}
            </Button>
          }
        />
      ) : items.length === 0 ? (
        <EmptyState
          title={strings.requests.emptyTitle}
          body={strings.requests.emptyBody}
          action={
            <Button variant="accent" className="gap-2" onClick={onExplore}>
              <Search className="h-4 w-4" aria-hidden="true" />
              {strings.requests.tabs.explore}
            </Button>
          }
        />
      ) : (
        items.map((request) => (
          <RequestCard
            key={request.id}
            request={request}
            onWithdraw={(target) => {
              setWithdrawError(false);
              setWithdrawn(false);
              setWithdrawTarget(target);
            }}
          />
        ))
      )}

      <Pagination
        page={page + 1}
        totalPages={totalPages}
        onPrevious={() => goToPage(Math.max(0, page - 1))}
        onNext={() => goToPage(page + 1)}
        className="mt-6"
      />

      <ConfirmDialog
        open={withdrawTarget !== null}
        onOpenChange={(open) => {
          if (!open) setWithdrawTarget(null);
        }}
        title={strings.requests.withdrawTitle}
        description={strings.requests.withdrawBody}
        confirmLabel={strings.requests.withdraw}
        busyLabel={strings.requests.withdrawing}
        busy={withdraw.isPending}
        error={withdrawError}
        errorMessage={strings.error.generic}
        onConfirm={() => void confirmWithdraw()}
      />
    </div>
  );
}
