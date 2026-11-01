import { Library, X } from "lucide-react";
import { Link } from "@tanstack/react-router";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import type { MediaRequest } from "@/features/requests/hooks/use-requests";
import { mediaTypeLabel } from "@/features/requests/lib/request-utils";
import { RequestStatusBadge } from "@/features/requests/components/RequestStatusBadge";
import { RequestThumb } from "@/features/requests/components/RequestThumb";
import { formatDate } from "@/lib/format";
import { strings } from "@/lib/strings";

/** One row of the requester's own inbox. */
export function RequestCard({
  request,
  onWithdraw,
}: {
  request: MediaRequest;
  onWithdraw: (request: MediaRequest) => void;
}) {
  const type = mediaTypeLabel(request.media_type);
  const detail =
    request.source === "manual" ? request.description : request.overview;
  // One badge after the title, on both the user and admin surfaces: the media
  // type, or "Manual" for a fallback row that has none. The provider name is
  // not useful to a requester.
  const badge =
    type ?? (request.source === "manual" ? strings.requests.sourceManual : null);
  // The inbox read resolves the provider key against the viewer's granted
  // libraries. A resolved "owned" request (or a title that was already there)
  // can be opened directly instead of only being reported as available.
  const entityId = request.existing_entity_id;
  const libraryTarget = request.media_type === "tv" ? "/show/$id" : "/item/$id";

  return (
    <article className="flex gap-4 rounded-xl border border-outline-variant/30 bg-surface-container p-4">
      <RequestThumb src={request.poster_url} title={request.title} />
      <div className="min-w-0 flex-1 space-y-2">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="min-w-0">
            <h2 className="truncate font-medium text-on-surface">
              {request.title}
              {request.year != null && (
                <span className="ml-1.5 font-normal text-on-surface-variant">
                  ({request.year})
                </span>
              )}
            </h2>
            {badge && (
              <p className="mt-1 text-xs text-on-surface-variant">
                <Badge variant="outline">{badge}</Badge>
              </p>
            )}
          </div>
          <RequestStatusBadge status={request.status} />
        </div>

        {detail && (
          <p className="line-clamp-3 whitespace-pre-line text-sm text-on-surface-variant">
            {detail}
          </p>
        )}
        {request.note && (
          <p className="whitespace-pre-line text-sm text-on-surface-variant">
            <span className="text-on-surface">{strings.requests.note}: </span>
            {request.note}
          </p>
        )}

        <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
          <p className="text-xs text-on-surface-variant">
            {strings.requests.requested(formatDate(request.created_at))}
          </p>
          <div className="flex items-center gap-2">
            {entityId != null &&
              (request.media_type === "movie" || request.media_type === "tv") && (
                <Button asChild variant="outline" size="sm" className="gap-1">
                  <Link to={libraryTarget} params={{ id: entityId }}>
                    <Library className="h-3.5 w-3.5" aria-hidden="true" />
                    {strings.requests.openInLibrary}
                  </Link>
                </Button>
              )}
            {request.status === "pending" && (
              <Button
                variant="outline"
                size="sm"
                className="gap-1"
                onClick={() => onWithdraw(request)}
              >
                <X className="h-3.5 w-3.5" aria-hidden="true" />
                {strings.requests.withdraw}
              </Button>
            )}
          </div>
        </div>
      </div>
    </article>
  );
}
