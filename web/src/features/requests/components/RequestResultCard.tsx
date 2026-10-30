import { Badge } from "@/components/ui/Badge";
import { ArtImage } from "@/components/ui/ArtImage";
import type { MediaRequestCandidate } from "@/features/requests/hooks/use-requests";
import { mediaTypeLabel } from "@/features/requests/lib/request-utils";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** One rich provider search result in the Explore tab. The provider search
 *  payload already carries the synopsis/poster, so selecting a card never
 *  triggers another fetch. */
export function RequestResultCard({
  candidate,
  onSelect,
}: {
  candidate: MediaRequestCandidate;
  onSelect: (candidate: MediaRequestCandidate) => void;
}) {
  const mediaType = mediaTypeLabel(candidate.media_type) ?? candidate.media_type;

  return (
    <button
      type="button"
      onClick={() => onSelect(candidate)}
      aria-label={strings.requests.requestTitle(candidate.title)}
      className={cn(
        "group flex w-full gap-3 rounded-xl border border-outline-variant/30 bg-surface-container p-3 text-left transition-all",
        "hover:-translate-y-0.5 hover:border-accent-sea-glass/60 hover:bg-surface-container-high hover:shadow-lg",
        "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent-sea-glass",
      )}
    >
      <ArtImage
        src={candidate.poster_url}
        alt={candidate.title}
        className="h-28 w-[4.7rem] shrink-0 rounded-lg object-cover shadow-md"
      />
      <div className="flex min-w-0 flex-1 flex-col gap-1.5">
        <div className="min-w-0">
          <h3 className="truncate font-medium text-on-surface">
            {candidate.title}
            {candidate.year != null && (
              <span className="ml-1 font-normal text-on-surface-variant">
                ({candidate.year})
              </span>
            )}
          </h3>
          <div className="mt-1 flex flex-wrap items-center gap-1.5">
            <Badge variant="outline">{mediaType}</Badge>
            {candidate.in_library && (
              <Badge
                variant="accent"
                title={strings.requests.inLibraryTitle}
                className="px-1.5 py-0 text-[10px] uppercase"
              >
                {strings.requests.inLibrary}
              </Badge>
            )}
          </div>
        </div>
        {candidate.overview && (
          <p className="line-clamp-3 text-sm text-on-surface-variant">
            {candidate.overview}
          </p>
        )}
      </div>
    </button>
  );
}
