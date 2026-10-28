import { useState } from "react";
import { Plus } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { RequestCard } from "@/features/requests/components/RequestCard";
import { RequestDialog } from "@/features/requests/components/RequestDialog";
import {
  REQUEST_PAGE_SIZE,
  useMyRequests,
  useWithdrawRequest,
  type MediaRequest,
} from "@/features/requests/hooks/use-requests";
import { strings } from "@/lib/strings";

/** The non-admin request inbox: provider search, manual fallback, statuses,
 *  and withdrawal. */
export function RequestsPage() {
  const [page, setPage] = useState(0);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [banner, setBanner] = useState<string | null>(null);
  const [withdrawTarget, setWithdrawTarget] = useState<MediaRequest | null>(null);
  const [withdrawError, setWithdrawError] = useState(false);
  const { data, isPending, isError, refetch } = useMyRequests(page);
  const withdraw = useWithdrawRequest();

  const total = data?.total ?? 0;
  const totalPages = Math.max(1, Math.ceil(total / REQUEST_PAGE_SIZE));
  const items = data?.items ?? [];

  async function confirmWithdraw() {
    if (!withdrawTarget) return;
    setWithdrawError(false);
    try {
      await withdraw.mutateAsync(withdrawTarget.id);
      setWithdrawTarget(null);
      setBanner(strings.requests.withdrawn);
      if (items.length === 1 && page > 0) setPage((current) => current - 1);
    } catch {
      setWithdrawError(true);
    }
  }

  return (
    <div className="mx-auto max-w-3xl py-4">
      <div className="mb-8 flex flex-wrap items-start justify-between gap-4 border-b border-outline-variant/30 pb-4">
        <div>
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">
            {strings.requests.title}
          </h1>
          <p className="mt-2 text-body-md text-on-surface-variant">{strings.requests.body}</p>
        </div>
        <Button variant="accent" className="gap-2" onClick={() => setDialogOpen(true)}>
          <Plus className="h-4 w-4" aria-hidden="true" />
          {strings.requests.requestSomething}
        </Button>
      </div>

      {banner && (
        <p
          role="status"
          className="mb-4 rounded-lg border border-accent-sea-glass/30 bg-accent-sea-glass/10 px-4 py-3 text-sm text-on-surface"
        >
          {banner}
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
            <Button variant="accent" onClick={() => setDialogOpen(true)}>
              {strings.requests.requestSomething}
            </Button>
          }
        />
      ) : (
        <div className="space-y-3">
          {items.map((request) => (
            <RequestCard
              key={request.id}
              request={request}
              onWithdraw={(target) => {
                setWithdrawError(false);
                setWithdrawTarget(target);
              }}
            />
          ))}
        </div>
      )}

      {totalPages > 1 && (
        <div className="mt-6 flex items-center justify-between gap-3 border-t border-outline-variant/20 pt-4">
          <Button
            variant="outline"
            size="sm"
            disabled={page <= 0}
            onClick={() => setPage((current) => Math.max(0, current - 1))}
          >
            {strings.requests.previous}
          </Button>
          <span className="text-label-md text-on-surface-variant">
            {strings.requests.pageLabel(page + 1, totalPages)}
          </span>
          <Button
            variant="outline"
            size="sm"
            disabled={page >= totalPages - 1}
            onClick={() => setPage((current) => current + 1)}
          >
            {strings.requests.next}
          </Button>
        </div>
      )}

      {dialogOpen && (
        <RequestDialog
          onClose={() => setDialogOpen(false)}
          onCreated={() => {
            setBanner(strings.requests.sent);
            setPage(0);
          }}
        />
      )}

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
