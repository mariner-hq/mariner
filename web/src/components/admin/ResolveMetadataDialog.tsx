import { useEffect, useState, type FormEvent } from "react";
import { Check, Loader2, Search } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Select } from "@/components/ui/Select";
import { ArtImage } from "@/components/ui/ArtImage";
import { EmptyState } from "@/components/ui/EmptyState";
import {
  useApplyProviderMetadata,
  useApplyShowMetadata,
  useMetadataProviders,
  useSearchProvider,
  useSearchShowProvider,
} from "@/hooks/use-health";
import { candidateTypeLabel } from "@/features/media-health/lib/media-health";
import { cn } from "@/lib/utils";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type MetadataCandidateResponse = components["schemas"]["MetadataCandidateResponse"];
type ApplyShowMetadataResponse = components["schemas"]["ApplyShowMetadataResponse"];

/** `kind` selects the API family (item vs show endpoints). */
export interface ResolveTarget {
  id: string;
  label: string;
  kind: "item" | "show";
  /** Used to pick the default provider; shows are always "tv" and item rows
   *  default to "movie". */
  libraryType?: "movie" | "tv" | "music";
}

/** Manual metadata resolve for items and shows: search a provider or type its id,
 *  then apply; the backend persists the entry so the target leaves its health
 *  bucket. */
export function ResolveMetadataDialog({
  item,
  onClose,
  onApplied,
}: {
  item: ResolveTarget;
  onClose: () => void;
  /** Optional hook for callers outside the admin health page to refresh detail queries. */
  onApplied?: () => void;
}) {
  const { data: providers, isPending: providersPending } = useMetadataProviders();
  const searchProvider = useSearchProvider();
  const applyProvider = useApplyProviderMetadata();
  const searchShowProvider = useSearchShowProvider();
  const applyShow = useApplyShowMetadata();

  const names = providers?.names ?? [];

  const libraryType: "movie" | "tv" | "music" =
    item.kind === "show" ? "tv" : (item.libraryType ?? "movie");

  const [provider, setProvider] = useState("");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<MetadataCandidateResponse[]>([]);
  const [searched, setSearched] = useState(false);
  const [providerId, setProviderId] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [applied, setApplied] = useState(false);
  /** The apply response for shows — remaining gaps, when any. */
  const [applyResult, setApplyResult] = useState<ApplyShowMetadataResponse | null>(null);

  // Preselect the default provider for this media type once the list arrives
  // (read from the API's per-type defaults), falling back to the first.
  useEffect(() => {
    if (!provider && providers && providers.names.length > 0) {
      const defaults = providers.defaults;
      const defaultForType =
        libraryType === "music"
          ? defaults.music
          : libraryType === "tv"
            ? defaults.tv
            : defaults.movie;
      setProvider(defaultForType ?? providers.names[0]);
    }
  }, [providers, provider, libraryType]);

  const searching = item.kind === "show" ? searchShowProvider.isPending : searchProvider.isPending;
  const applying = item.kind === "show" ? applyShow.isPending : applyProvider.isPending;

  function runSearch(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = query.trim();
    if (!provider || !trimmed) return;
    setError(null);
    const onSuccess = (candidates: MetadataCandidateResponse[]) => {
      setResults(candidates);
      setSearched(true);
    };
    const onError = () => setError(strings.admin.healthReal.searchFailedBody);
    if (item.kind === "show") {
      searchShowProvider.mutate(
        { showId: item.id, provider, query: trimmed },
        { onSuccess, onError },
      );
    } else {
      searchProvider.mutate(
        { itemId: item.id, provider, query: trimmed },
        { onSuccess, onError },
      );
    }
  }

  function apply() {
    if (!provider || !providerId.trim()) return;
    setError(null);
    const onSuccess = (data?: ApplyShowMetadataResponse) => {
      setApplied(true);
      setApplyResult(data ?? null);
      onApplied?.();
    };
    // Apply failure is distinct from a failed search — its own copy.
    const onError = (error: unknown) => setError(
      isApiError(error) && error.code === "unprocessable_entity"
        ? apiErrorMessage(error)
        : strings.admin.healthReal.applyFailedBody,
    );
    if (item.kind === "show") {
      applyShow.mutate(
        { showId: item.id, provider, providerId: providerId.trim() },
        { onSuccess, onError },
      );
    } else {
      applyProvider.mutate(
        { itemId: item.id, provider, providerId: providerId.trim() },
        {
          onSuccess: () => {
            setApplied(true);
            setApplyResult(null);
            onApplied?.();
          },
          onError,
        },
      );
    }
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      className="max-w-lg"
      title={strings.admin.healthReal.fixMetadata}
      description={item.label}
    >
      {applied ? (
        <div className="space-y-4">
          <p className="flex items-center gap-2 text-sm text-accent-sea-glass">
            <Check className="h-4 w-4" aria-hidden="true" />
            {strings.admin.healthReal.applied}
          </p>
          {item.kind === "show" &&
            applyResult &&
            (applyResult.remaining.incomplete_episodes > 0 || applyResult.remaining.missing_poster) && (
              <div className="space-y-1.5 rounded-lg border border-outline-variant/30 bg-surface-container p-3 text-sm">
                <p className="font-medium text-on-surface">{strings.admin.healthReal.remainingGaps}</p>
                {applyResult.remaining.missing_poster && (
                  <p className="text-xs text-on-surface-variant">{strings.admin.healthReal.remainingGapsPoster}</p>
                )}
                {applyResult.remaining.incomplete_episodes > 0 && (
                  <>
                    <p className="text-xs text-on-surface-variant">
                      {strings.admin.healthReal.remainingGapsCount(applyResult.remaining.incomplete_episodes)}
                    </p>
                    <ul className="max-h-28 space-y-0.5 overflow-y-auto text-xs text-on-surface-variant">
                      {applyResult.remaining.episodes.map((path) => (
                        <li key={path} className="truncate" dir="ltr" title={path}>
                          {path}
                        </li>
                      ))}
                    </ul>
                  </>
                )}
              </div>
            )}
          <div className="flex justify-end">
            <Button variant="accent" onClick={onClose}>
              {strings.common.close}
            </Button>
          </div>
        </div>
      ) : (
        <div className="space-y-5">
          <div className="space-y-2">
            <Label htmlFor="resolve-provider">{strings.admin.healthReal.provider}</Label>
            {providersPending ? (
              <p className="text-sm text-on-surface-variant">{strings.common.loading}</p>
            ) : names.length === 0 ? (
              <EmptyState title={strings.admin.healthReal.providerEmpty} />
            ) : (
              <Select
                id="resolve-provider"
                value={provider}
                onChange={(event) => {
                  setProvider(event.target.value);
                  setResults([]);
                  setSearched(false);
                  setProviderId("");
                }}
                options={names.map((name) => ({ value: name, label: name }))}
                className="w-full"
              />
            )}
          </div>

          {names.length > 0 && (
            <>
              <form className="space-y-2" onSubmit={runSearch}>
                <Label htmlFor="resolve-query">{strings.admin.healthReal.query}</Label>
                <div className="flex gap-2">
                  <Input
                    id="resolve-query"
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                    placeholder={strings.admin.healthReal.queryPlaceholder}
                  />
                  <Button type="submit" variant="outline" className="shrink-0 gap-1.5" disabled={searching}>
                    {searching ? (
                      <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                    ) : (
                      <Search className="h-4 w-4" aria-hidden="true" />
                    )}
                    {searching ? strings.admin.healthReal.searching : strings.admin.healthReal.search}
                  </Button>
                </div>
              </form>

              {searched && results.length === 0 && (
                <p className="text-sm text-on-surface-variant">{strings.admin.healthReal.noResults}</p>
              )}
              {results.length > 0 && (
                <div className="space-y-1.5">
                  <p className="text-label-md uppercase tracking-wider text-on-surface-variant">
                    {strings.admin.healthReal.searchResults}
                  </p>
                  <ul className="max-h-44 space-y-1.5 overflow-y-auto">
                    {results.map((candidate) => {
                      const selected = providerId === candidate.provider_id;
                      return (
                        <li key={candidate.provider_id}>
                          <button
                            type="button"
                            onClick={() => setProviderId(candidate.provider_id)}
                            aria-pressed={selected}
                            className={cn(
                              "flex w-full items-center gap-3 rounded-lg border px-3 py-2 text-start text-sm transition-colors",
                              selected
                                ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                                : "border-outline-variant/30 bg-surface-container text-on-surface hover:border-outline-variant",
                            )}
                          >
                            <ArtImage
                              src={candidate.poster_url}
                              alt={candidate.title}
                              className="h-14 w-10 shrink-0 rounded object-cover"
                            />
                            <span className="min-w-0 flex-1">
                              <span className="block truncate font-medium">{candidate.title}</span>
                              <span className="block text-xs text-on-surface-variant">
                                {candidate.year ?? strings.common.none} · {candidateTypeLabel(candidate.media_type)}
                              </span>
                            </span>
                            <span className="shrink-0 font-mono text-xs text-on-surface-variant">{candidate.provider_id}</span>
                          </button>
                        </li>
                      );
                    })}
                  </ul>
                </div>
              )}

              <div className="space-y-2">
                <Label htmlFor="resolve-provider-id">{strings.admin.healthReal.providerId}</Label>
                <Input
                  id="resolve-provider-id"
                  value={providerId}
                  onChange={(event) => setProviderId(event.target.value)}
                  placeholder={strings.admin.healthReal.providerIdPlaceholder}
                />
              </div>
            </>
          )}

          {error && (
            <p role="alert" className="text-sm text-error">
              {error}
            </p>
          )}

          {names.length > 0 && (
            <div className="flex justify-end gap-3 border-t border-outline-variant/30 pt-4">
              <Button variant="outline" onClick={onClose}>
                {strings.common.cancel}
              </Button>
              <Button
                variant="accent"
                onClick={apply}
                disabled={!providerId.trim() || applying}
              >
                {applying ? strings.admin.healthReal.applying : strings.admin.healthReal.apply}
              </Button>
            </div>
          )}
        </div>
      )}
    </Dialog>
  );
}
