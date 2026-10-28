import { useState } from "react";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { Check, Library, X } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { Tabs } from "@/components/ui/Tabs";
import { RequestStatusBadge } from "@/features/requests/components/RequestStatusBadge";
import { RequestThumb } from "@/features/requests/components/RequestThumb";
import {
  ADMIN_REQUEST_PAGE_SIZE,
  useAdminRequests,
  useResolveRequest,
  type AdminMediaRequest,
} from "@/features/requests/hooks/use-admin-requests";
import { mediaTypeLabel, requestSourceLabel } from "@/features/requests/lib/request-utils";
import { isApiError } from "@/lib/api";
import { formatProvider, formatRelativeTime } from "@/lib/format";
import { REQUEST_FILTERS, type RequestFilter } from "@/lib/constants";
import { strings } from "@/lib/strings";

type ResolveAction = "added" | "declined" | "exists";

/** Admin request inbox — provider snapshots + manual fallbacks, with the three
 *  resolution actions. */
export function AdminRequestsPage() {
  const { filter } = useSearch({ from: "/auth-guard/shell/admin/requests" });
  const navigate = useNavigate();
  const [page, setPage] = useState(0);
  const [declineTarget, setDeclineTarget] = useState<AdminMediaRequest | null>(null);
  const [declineError, setDeclineError] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const { data, isPending, isError, refetch } = useAdminRequests(filter, page);
  const resolve = useResolveRequest();

  const items = data?.items ?? [];
  const total = data?.total ?? 0;
  const totalPages = Math.max(1, Math.ceil(total / ADMIN_REQUEST_PAGE_SIZE));
  const pendingCount = data?.pending_count ?? 0;

  const tabs = REQUEST_FILTERS.map((id) => ({
    id,
    label: strings.admin.requests.tabs[id],
  }));

  function changeFilter(next: RequestFilter) {
    setPage(0);
    void navigate({ to: "/admin/requests", search: { filter: next } });
  }

  function mark(row: AdminMediaRequest, action: ResolveAction) {
    setActionError(null);
    resolve.mutate(
      { id: row.request.id, action },
      {
        onError: (error) =>
          setActionError(
            isApiError(error) && error.code === "conflict"
              ? strings.admin.requests.alreadyHandled
              : strings.admin.requests.error,
          ),
      },
    );
  }

  async function confirmDecline() {
    if (!declineTarget) return;
    setDeclineError(false);
    try {
      await resolve.mutateAsync({ id: declineTarget.request.id, action: "declined" });
      setDeclineTarget(null);
      if (items.length === 1 && page > 0) setPage((current) => current - 1);
    } catch {
      setDeclineError(true);
    }
  }

  const empty =
    filter === "all" ? (
      <EmptyState
        title={strings.admin.requests.emptyAll}
        body={strings.admin.requests.emptyAllBody}
      />
    ) : (
      <EmptyState
        title={strings.admin.requests.emptyFilter}
        body={strings.admin.requests.emptyFilterBody}
      />
    );

  return (
    <AdminPageLayout
      title={strings.admin.requests.title}
      body={strings.admin.requests.body}
      subline={
        <p className="text-numeral-data text-accent-sea-glass">
          {strings.admin.requests.waiting(pendingCount)}
        </p>
      }
    >
      <Tabs
        tabs={tabs}
        value={filter}
        onValueChange={changeFilter}
        className="mb-4"
      />

      {actionError && (
        <p role="alert" className="mb-4 text-sm text-error">
          {actionError}
        </p>
      )}

      {isPending ? (
        <PageSkeleton shape="table" />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : items.length === 0 ? (
        empty
      ) : (
        <>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>{strings.admin.requests.request}</TableHead>
                <TableHead>{strings.admin.requests.requestedBy}</TableHead>
                <TableHead>{strings.admin.requests.requested}</TableHead>
                <TableHead>{strings.admin.requests.status}</TableHead>
                <TableHead className="text-right">{strings.admin.requests.actions}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {items.map((row) => {
                const request = row.request;
                const provider = formatProvider(request.provider);
                const type = mediaTypeLabel(request.media_type);
                const meta = [provider, type].filter(Boolean).join(" · ");
                const detail =
                  request.source === "manual" ? request.description : request.overview;
                return (
                  <TableRow key={request.id} className="align-top">
                    <TableCell>
                      <div className="flex gap-3">
                        {request.source === "provider" && (
                          <RequestThumb src={request.poster_url} title={request.title} />
                        )}
                        <div className="min-w-0 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="font-medium text-on-surface">
                              {request.title}
                              {request.year != null && (
                                <span className="ml-1 font-normal text-on-surface-variant">
                                  ({request.year})
                                </span>
                              )}
                            </span>
                            <Badge variant="outline">{requestSourceLabel(request.source)}</Badge>
                          </div>
                          {meta && <p className="text-xs text-on-surface-variant">{meta}</p>}
                          {detail && (
                            <p className="line-clamp-2 whitespace-pre-line text-xs text-on-surface-variant">
                              {detail}
                            </p>
                          )}
                          {request.note && (
                            <p className="whitespace-pre-line text-xs text-on-surface-variant">
                              {request.note}
                            </p>
                          )}
                          {request.source === "provider" && row.existing_entity_id && (
                            <Link
                              to={request.media_type === "tv" ? "/show/$id" : "/item/$id"}
                              params={{ id: row.existing_entity_id }}
                              className="inline-flex items-center gap-1 text-xs text-accent-sea-glass hover:underline"
                            >
                              <Library className="h-3.5 w-3.5" aria-hidden="true" />
                              {strings.admin.requests.openInLibrary}
                            </Link>
                          )}
                          {request.status === "pending" && !row.existing_entity_id && (
                            <Link
                              to="/search"
                              search={{ q: request.title, filter: "all" }}
                              className="text-xs text-on-surface-variant hover:text-accent-sea-glass"
                            >
                              {strings.admin.requests.findInLibrary}
                            </Link>
                          )}
                        </div>
                      </div>
                    </TableCell>
                    <TableCell>
                      <span className="block font-medium">
                        {row.requester_display_name ?? row.requester_username}
                      </span>
                      <span className="block text-xs text-on-surface-variant">
                        {strings.shell.atUsername(row.requester_username)}
                      </span>
                    </TableCell>
                    <TableCell className="whitespace-nowrap text-on-surface-variant">
                      {formatRelativeTime(request.created_at)}
                    </TableCell>
                    <TableCell>
                      <RequestStatusBadge status={request.status} />
                    </TableCell>
                    <TableCell className="text-right">
                      {request.status === "pending" ? (
                        <div className="flex flex-wrap justify-end gap-1.5">
                          <Button
                            variant="outline"
                            size="sm"
                            className="gap-1"
                            disabled={resolve.isPending}
                            onClick={() => mark(row, "added")}
                          >
                            <Check className="h-3.5 w-3.5" aria-hidden="true" />
                            {strings.admin.requests.markAdded}
                          </Button>
                          <Button
                            variant="outline"
                            size="sm"
                            className="gap-1"
                            disabled={resolve.isPending}
                            onClick={() => mark(row, "exists")}
                          >
                            <Library className="h-3.5 w-3.5" aria-hidden="true" />
                            {strings.admin.requests.markExists}
                          </Button>
                          <Button
                            variant="ghost"
                            size="sm"
                            className="gap-1"
                            disabled={resolve.isPending}
                            onClick={() => {
                              setDeclineError(false);
                              setDeclineTarget(row);
                            }}
                          >
                            <X className="h-3.5 w-3.5" aria-hidden="true" />
                            {strings.admin.requests.decline}
                          </Button>
                        </div>
                      ) : (
                        <span className="text-xs text-on-surface-variant">
                          {request.resolved_at != null
                            ? formatRelativeTime(request.resolved_at)
                            : ""}
                        </span>
                      )}
                    </TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>

          {totalPages > 1 && (
            <div className="mt-4 flex items-center justify-between gap-3 border-t border-outline-variant/20 pt-4">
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
        </>
      )}

      <ConfirmDialog
        open={declineTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeclineTarget(null);
        }}
        title={strings.admin.requests.declineTitle}
        description={strings.admin.requests.declineBody}
        confirmLabel={strings.admin.requests.decline}
        busyLabel={strings.common.loading}
        busy={resolve.isPending}
        error={declineError}
        errorMessage={strings.admin.requests.error}
        onConfirm={() => void confirmDecline()}
      />
    </AdminPageLayout>
  );
}
