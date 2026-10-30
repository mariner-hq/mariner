import { useState } from "react";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { Check, ExternalLink, Library, Search, X } from "lucide-react";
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
import { mediaTypeLabel } from "@/features/requests/lib/request-utils";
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
                const source =
                  request.source === "manual"
                    ? strings.admin.requests.manual
                    : (provider ?? strings.admin.requests.provider);
                const detail =
                  request.source === "manual" ? request.description : request.overview;
                const libraryTarget =
                  request.media_type === "tv" ? "/show/$id" : "/item/$id";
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
                            <Badge variant="outline">{source}</Badge>
                            {type && <Badge variant="outline">{type}</Badge>}
                            {request.source === "provider" && row.existing_entity_id && (
                              <Badge variant="accent">{strings.admin.requests.inLibrary}</Badge>
                            )}
                          </div>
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
                        </div>
                      </div>
                    </TableCell>
                    <TableCell className="whitespace-nowrap">
                      <span
                        className="block font-medium"
                        title={strings.shell.atUsername(row.requester_username)}
                      >
                        {row.requester_display_name ?? row.requester_username}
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
                        <div className="flex justify-end gap-1">
                          {row.existing_entity_id ? (
                            <Button asChild variant="outline" size="icon">
                              <Link
                                to={libraryTarget}
                                params={{ id: row.existing_entity_id }}
                                aria-label={strings.admin.requests.openInLibrary}
                                title={strings.admin.requests.openInLibrary}
                              >
                                <ExternalLink className="h-4 w-4" aria-hidden="true" />
                              </Link>
                            </Button>
                          ) : (
                            <Button asChild variant="outline" size="icon">
                              <Link
                                to="/search"
                                search={{ q: request.title, filter: "all" }}
                                aria-label={strings.admin.requests.findInLibrary}
                                title={strings.admin.requests.findInLibrary}
                              >
                                <Search className="h-4 w-4" aria-hidden="true" />
                              </Link>
                            </Button>
                          )}
                          <Button
                            variant="outline"
                            size="icon"
                            aria-label={strings.admin.requests.markAdded}
                            title={strings.admin.requests.markAdded}
                            disabled={resolve.isPending}
                            onClick={() => mark(row, "added")}
                          >
                            <Check className="h-4 w-4" aria-hidden="true" />
                          </Button>
                          <Button
                            variant="outline"
                            size="icon"
                            aria-label={strings.admin.requests.markExists}
                            title={strings.admin.requests.markExists}
                            disabled={resolve.isPending}
                            onClick={() => mark(row, "exists")}
                          >
                            <Library className="h-4 w-4" aria-hidden="true" />
                          </Button>
                          <Button
                            variant="ghost"
                            size="icon"
                            aria-label={strings.admin.requests.decline}
                            title={strings.admin.requests.decline}
                            disabled={resolve.isPending}
                            onClick={() => {
                              setDeclineError(false);
                              setDeclineTarget(row);
                            }}
                          >
                            <X className="h-4 w-4" aria-hidden="true" />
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
