import { Pagination } from "@/components/ui/Pagination";
import { RequestResultCard } from "@/features/requests/components/RequestResultCard";
import {
  EXPLORE_PAGE_SIZE,
  type MediaRequestCandidate,
} from "@/features/requests/hooks/use-requests";
import { strings } from "@/lib/strings";

/** The Explore result grid plus its fixed-size pagination. */
export function ExploreResults({
  candidates,
  page,
  onSelect,
  onPageChange,
}: {
  candidates: MediaRequestCandidate[];
  page: number;
  onSelect: (candidate: MediaRequestCandidate) => void;
  onPageChange: (page: number) => void;
}) {
  const totalPages = Math.max(1, Math.ceil(candidates.length / EXPLORE_PAGE_SIZE));
  const currentPage = Math.min(page, totalPages - 1);
  const visible = candidates.slice(
    currentPage * EXPLORE_PAGE_SIZE,
    currentPage * EXPLORE_PAGE_SIZE + EXPLORE_PAGE_SIZE,
  );

  return (
    <div className="space-y-2">
      <p className="text-xs uppercase tracking-wider text-on-surface-variant">
        {strings.requests.results}
      </p>
      <div className="grid gap-3 md:grid-cols-2">
        {visible.map((candidate) => (
          <RequestResultCard
            key={`${candidate.provider}:${candidate.provider_id}`}
            candidate={candidate}
            onSelect={onSelect}
          />
        ))}
      </div>
      <Pagination
        page={currentPage + 1}
        totalPages={totalPages}
        onPrevious={() => onPageChange(Math.max(0, currentPage - 1))}
        onNext={() => onPageChange(Math.min(totalPages - 1, currentPage + 1))}
      />
    </div>
  );
}
