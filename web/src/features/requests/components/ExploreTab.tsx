import { useState, type FormEvent } from "react";
import { Search } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Skeleton } from "@/components/ui/Skeleton";
import { ManualRequestForm } from "@/features/requests/components/ManualRequestForm";
import { RequestComposerDialog } from "@/features/requests/components/RequestComposerDialog";
import { RequestResultCard } from "@/features/requests/components/RequestResultCard";
import {
  useRequestSearch,
  type MediaRequest,
  type MediaRequestCandidate,
} from "@/features/requests/hooks/use-requests";
import {
  isProviderUnavailable,
  providerErrorCopy,
} from "@/features/requests/lib/request-utils";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

const MEDIA_TYPES = [
  { value: "movie", label: strings.requests.movies },
  { value: "tv", label: strings.requests.tvShows },
] as const;

const SEARCH_SKELETON_IDS = ["one", "two", "three", "four", "five", "six"] as const;

/** The Explore tab: one provider search that already carries title, year,
 *  synopsis, poster, and the in-library tag. Selecting a result opens a small
 *  note/send composer; the results stay put. */
export function ExploreTab({ onCreated }: { onCreated: (request: MediaRequest) => void }) {
  const [mediaType, setMediaType] = useState<string>("movie");
  const [typedQuery, setTypedQuery] = useState("");
  const [submittedQuery, setSubmittedQuery] = useState("");
  const [selected, setSelected] = useState<MediaRequestCandidate | null>(null);
  const search = useRequestSearch(mediaType, submittedQuery);

  const providerUnavailable = search.isError && isProviderUnavailable(search.error);

  function runSearch(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const text = typedQuery.trim();
    if (text.length < 2) return;
    setSelected(null);
    setSubmittedQuery(text);
  }

  function changeQuery(value: string) {
    setTypedQuery(value);
    // The native search-clear X must clear the active result set too.
    if (!value.trim()) {
      setSubmittedQuery("");
      setSelected(null);
    }
  }

  function changeMediaType(value: string) {
    setMediaType(value);
    setSubmittedQuery("");
    setSelected(null);
  }

  return (
    <div className="space-y-5">
      <div className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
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
              setSubmittedQuery("");
            }}
          />
        </div>
      ) : search.isError ? (
        <p role="alert" className="text-sm text-error">
          {providerErrorCopy(search.error)}
        </p>
      ) : search.isFetching ? (
        <div className="grid gap-3 md:grid-cols-2">
          {SEARCH_SKELETON_IDS.map((id) => (
            <Skeleton key={id} className="h-36 w-full rounded-xl" />
          ))}
        </div>
      ) : search.isSuccess && search.data.length === 0 && submittedQuery ? (
        <div className="rounded-xl border border-outline-variant/30 bg-surface-container p-8 text-center">
          <p className="font-medium text-on-surface">{strings.requests.noResultsTitle}</p>
          <p className="mt-1 text-sm text-on-surface-variant">
            {strings.requests.noResultsBody}
          </p>
        </div>
      ) : search.isSuccess && search.data.length > 0 ? (
        <div className="space-y-2">
          <p className="text-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.requests.results}
          </p>
          <div className={cn("grid gap-3", "md:grid-cols-2")}>
            {search.data.map((candidate) => (
              <RequestResultCard
                key={`${candidate.provider}:${candidate.provider_id}`}
                candidate={candidate}
                onSelect={setSelected}
              />
            ))}
          </div>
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
