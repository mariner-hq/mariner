import { useEffect, useState } from "react";
import { Search } from "lucide-react";
import { Skeleton } from "@/components/ui/Skeleton";
import { ExploreResults } from "@/features/requests/components/ExploreResults";
import { ExploreSearchForm } from "@/features/requests/components/ExploreSearchForm";
import { ProviderUnavailablePanel } from "@/features/requests/components/ProviderUnavailablePanel";
import { RequestComposerDialog } from "@/features/requests/components/RequestComposerDialog";
import {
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

const SEARCH_SKELETON_IDS = ["one", "two", "three", "four", "five", "six"] as const;

/** The Explore tab: URL-owned search/type/page state, a draft query, the
 *  result grid, and the composer for one selected candidate. */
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

  const results = search.data;
  const hasResults = results !== undefined && results.length > 0;
  // A failed *background* refetch keeps the last good results on screen; only
  // a failure with nothing to show becomes an error/fallback state.
  const noData = results === undefined || results.length === 0;
  const providerUnavailable =
    search.isError && noData && isProviderUnavailable(search.error);
  const failed = search.isError && noData;
  const loading = search.isPending && submittedQuery.length >= 2;

  function runSearch() {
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
      <ExploreSearchForm
        mediaType={mediaType}
        typedQuery={typedQuery}
        searching={search.isFetching}
        onQueryChange={changeQuery}
        onTypeChange={changeMediaType}
        onSubmit={runSearch}
      />

      {providerUnavailable ? (
        <ProviderUnavailablePanel
          error={search.error}
          initialTitle={typedQuery.trim()}
          onCreated={onCreated}
          onCancel={() => {
            setTypedQuery("");
            onClear();
          }}
        />
      ) : failed ? (
        <p role="alert" className="text-sm text-error">
          {providerErrorCopy(search.error)}
        </p>
      ) : loading ? (
        <div className="grid gap-3 md:grid-cols-2">
          {SEARCH_SKELETON_IDS.map((id) => (
            <Skeleton key={id} className="h-36 w-full rounded-xl" />
          ))}
        </div>
      ) : noData && submittedQuery ? (
        <div className="rounded-xl border border-outline-variant/30 bg-surface-container p-8 text-center">
          <p className="font-medium text-on-surface">{strings.requests.noResultsTitle}</p>
          <p className="mt-1 text-sm text-on-surface-variant">
            {strings.requests.noResultsBody}
          </p>
        </div>
      ) : hasResults ? (
        <ExploreResults
          candidates={results}
          page={page}
          onSelect={setSelected}
          onPageChange={onPageChange}
        />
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
