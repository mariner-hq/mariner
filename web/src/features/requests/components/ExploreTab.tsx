import { useEffect, useState, type FormEvent } from "react";
import { Search } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Pagination } from "@/components/ui/Pagination";
import { Skeleton } from "@/components/ui/Skeleton";
import { ManualRequestForm } from "@/features/requests/components/ManualRequestForm";
import { RequestComposerDialog } from "@/features/requests/components/RequestComposerDialog";
import { RequestResultCard } from "@/features/requests/components/RequestResultCard";
import {
  EXPLORE_PAGE_SIZE,
  useRequestSearch,
  type MediaRequest,
  type MediaRequestCandidate,
  type RequestMediaTypeFilter,
} from "@/features/requests/hooks/use-requests";
import {
  isProviderUnavailable,
  providerErrorCopy,
} from "@/features/requests/lib/request-utils";
import { strings } from "@/lib/strings";

const MEDIA_TYPES: { value: RequestMediaTypeFilter; label: string }[] = [
  { value: "all", label: strings.requests.allTypes },
  { value: "movie", label: strings.requests.movies },
  { value: "tv", label: strings.requests.tvShows },
];

const SEARCH_SKELETON_IDS = ["one", "two", "three", "four", "five", "six"] as const;
const EMPTY_CANDIDATES: MediaRequestCandidate[] = [];

/** The Explore tab: one provider search across movies and TV (or one type),
 *  returning cards that already carry title, year, synopsis, poster, and the
 *  viewer-scoped owned tag. The page state is URL-owned; this component keeps
 *  only the draft query and the composer selection. */
export function ExploreTab({
  mediaType,
  submittedQuery,
  page,
  onMediaTypeChange,
  onSubmit,
  onClear,
  onPageChange,
  onCreated,
}: {
  mediaType: RequestMediaTypeFilter;
  submittedQuery: string;
  page: number;
  onMediaTypeChange: (value: RequestMediaTypeFilter) => void;
  onSubmit: (query: string) => void;
  onClear: () => void;
  onPageChange: (page: number) => void;
  onCreated: (request: MediaRequest) => void;
}) {
  const [typedQuery, setTypedQuery] = useState(submittedQuery);
  const [selected, setSelected] = useState<MediaRequestCandidate | null>(null);
  const search = useRequestSearch(mediaType, submittedQuery);

  // Back/forward or a tab switch can change the URL-owned query underneath the
  // draft field.
  useEffect(() => {
    setTypedQuery(submittedQuery);
  }, [submittedQuery]);

  // Only a failure with no data replaces the results with the manual fallback;
  // a failed background refetch keeps the last good results on screen.
  const providerUnavailable =
    search.isError &&
    search.data === undefined &&
    isProviderUnavailable(search.error);
  const failed = search.isError && search.data === undefined;
  const results = search.data ?? EMPTY_CANDIDATES;
  const totalPages = Math.max(1, Math.ceil(results.length / EXPLORE_PAGE_SIZE));
  const currentPage = Math.min(page, totalPages - 1);
  const visible = results.slice(
    currentPage * EXPLORE_PAGE_SIZE,
    currentPage * EXPLORE_PAGE_SIZE + EXPLORE_PAGE_SIZE,
  );

  function runSearch(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const text = typedQuery.trim();
    if (text.length < 2) return;
    setSelected(null);
    onSubmit(text);
  }

  function changeQuery(value: string) {
    setTypedQuery(value);
    // The native search-clear X must clear the active result set too.
    if (!value.trim()) {
      setSelected(null);
      onClear();
    }
  }

  function changeMediaType(value: RequestMediaTypeFilter) {
    setSelected(null);
    onMediaTypeChange(value);
  }

  return (
    <div className="space-y-5">
      <div className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
        <div role="group" aria-label={strings.requests.mediaType} className="flex gap-2">
          {MEDIA_TYPES.map((option) => (
            <Button
              key={option.value}
              type="button"
              size="sm"
              variant={mediaType === option.value ? "accent" : "outline"}
              aria-pressed={mediaType === option.value}
              onClick={() => changeMediaType(option.value)}
            >
              {option.label}
            </Button>
          ))}
        </div>

        <form className="mt-4 space-y-2" onSubmit={runSearch}>
          <Label htmlFor="request-search">{strings.requests.searchLabel}</Label>
          <div className="flex gap-2">
            <Input
              id="request-search"
              type="search"
              value={typedQuery}
              onChange={(event) => changeQuery(event.target.value)}
              placeholder={strings.requests.searchPlaceholder}
            />
            <Button
              type="submit"
              variant="outline"
              className="shrink-0 gap-1.5"
              disabled={typedQuery.trim().length < 2 || search.isFetching}
            >
              <Search className="h-4 w-4" aria-hidden="true" />
              {search.isFetching ? strings.requests.searching : strings.requests.search}
            </Button>
          </div>
        </form>
      </div>

      {providerUnavailable ? (
        <div className="space-y-4">
          <div role="alert" className="space-y-1 rounded-lg border border-warning/30 bg-warning/10 p-3">
            <p className="font-medium text-on-surface">
              {strings.requests.providerUnavailableTitle}
            </p>
            <p className="text-sm text-on-surface-variant">
              {strings.requests.providerUnavailableBody}
            </p>
            <p className="text-xs text-on-surface-variant">
              {providerErrorCopy(search.error)}
            </p>
          </div>
          <ManualRequestForm
            initialTitle={typedQuery.trim()}
            onCreated={onCreated}
            onCancel={() => {
              setTypedQuery("");
              onClear();
            }}
          />
        </div>
      ) : failed ? (
        <p role="alert" className="text-sm text-error">
          {providerErrorCopy(search.error)}
        </p>
      ) : search.isPending && submittedQuery.length >= 2 ? (
        <div className="grid gap-3 md:grid-cols-2">
          {SEARCH_SKELETON_IDS.map((id) => (
            <Skeleton key={id} className="h-36 w-full rounded-xl" />
          ))}
        </div>
      ) : results.length === 0 && submittedQuery ? (
        <div className="rounded-xl border border-outline-variant/30 bg-surface-container p-8 text-center">
          <p className="font-medium text-on-surface">{strings.requests.noResultsTitle}</p>
          <p className="mt-1 text-sm text-on-surface-variant">
            {strings.requests.noResultsBody}
          </p>
        </div>
      ) : results.length > 0 ? (
        <div className="space-y-2">
          <p className="text-xs uppercase tracking-wider text-on-surface-variant">
            {strings.requests.results}
          </p>
          <div className="grid gap-3 md:grid-cols-2">
            {visible.map((candidate) => (
              <RequestResultCard
                key={`${candidate.provider}:${candidate.provider_id}`}
                candidate={candidate}
                onSelect={setSelected}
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
      ) : (
        <div className="rounded-xl border border-dashed border-outline-variant/50 px-6 py-12 text-center">
          <Search className="mx-auto h-8 w-8 text-on-surface-variant" aria-hidden="true" />
          <p className="mt-3 font-medium text-on-surface">
            {strings.requests.exploreIntroTitle}
          </p>
          <p className="mt-1 text-sm text-on-surface-variant">
            {strings.requests.exploreIntroBody}
          </p>
        </div>
      )}

      {selected && (
        <RequestComposerDialog
          candidate={selected}
          onClose={() => setSelected(null)}
          onCreated={onCreated}
        />
      )}
    </div>
  );
}
