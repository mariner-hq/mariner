import { useState, type FormEvent } from "react";
import { Loader2, Search } from "lucide-react";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Select } from "@/components/ui/Select";
import { useSearchProvider, useSearchShowProvider } from "@/hooks/use-health";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import {
  candidateTypeLabel,
  defaultProviderFor,
  searchQueryForRow,
  type MatchDraft,
  type MetadataCandidate,
  type MetadataProviders,
  type PendingRow,
} from "../lib/media-health";

export function MatchStep({
  target,
  providers,
  providersPending,
  draft,
  onUse,
  onClear,
}: {
  target: PendingRow;
  providers: MetadataProviders | undefined;
  providersPending: boolean;
  draft?: MatchDraft;
  onUse: (draft: MatchDraft) => void;
  onClear: () => void;
}) {
  const searchItem = useSearchProvider();
  const searchShow = useSearchShowProvider();
  const [provider, setProvider] = useState(draft?.provider ?? "");
  const [query, setQuery] = useState(searchQueryForRow(target));
  const [providerId, setProviderId] = useState(draft?.providerId ?? "");
  const [selected, setSelected] = useState<MetadataCandidate | undefined>(draft?.candidate);
  const [results, setResults] = useState<MetadataCandidate[]>([]);
  const [searched, setSearched] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const effectiveProvider = provider || defaultProviderFor(target, providers);
  const searching = target.kind === "show" ? searchShow.isPending : searchItem.isPending;

  function runSearch(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = query.trim();
    if (!effectiveProvider || !trimmed) return;
    setError(null);
    const onSuccess = (candidates: MetadataCandidate[]) => {
      setResults(candidates);
      setSearched(true);
    };
    const onError = () => setError(strings.admin.healthReal.searchFailedBody);
    if (target.kind === "show") {
      searchShow.mutate(
        { showId: target.id, provider: effectiveProvider, query: trimmed },
        { onSuccess, onError },
      );
    } else {
      searchItem.mutate(
        { itemId: target.id, provider: effectiveProvider, query: trimmed },
        { onSuccess, onError },
      );
    }
  }

  function chooseCandidate(candidate: MetadataCandidate) {
    setSelected(candidate);
    setProviderId(candidate.provider_id);
    onUse({
      row: target,
      provider: effectiveProvider,
      providerId: candidate.provider_id,
      candidate,
    });
  }

  function chooseTypedId() {
    const id = providerId.trim();
    if (!id) return;
    setSelected(undefined);
    onUse({ row: target, provider: effectiveProvider, providerId: id });
  }

  return (
    <div className="space-y-4">
      <div className="space-y-2">
        <Label htmlFor="journey-provider">{strings.admin.healthReal.provider}</Label>
        {providersPending ? (
          <p className="text-sm text-on-surface-variant">{strings.common.loading}</p>
        ) : !providers || providers.names.length === 0 ? (
          <p className="text-sm text-on-surface-variant">{strings.admin.healthReal.providerEmpty}</p>
        ) : (
          <Select
            id="journey-provider"
            value={effectiveProvider}
            onChange={(event) => {
              setProvider(event.target.value);
              setResults([]);
              setSearched(false);
              setSelected(undefined);
              setProviderId("");
              onClear();
            }}
            options={providers.names.map((name) => ({ value: name, label: name }))}
            className="w-full"
          />
        )}
      </div>

      {providers && providers.names.length > 0 && (
        <>
          <form className="space-y-2" onSubmit={runSearch}>
            <Label htmlFor="journey-query">{strings.admin.healthReal.query}</Label>
            <div className="flex gap-2">
              <Input
                id="journey-query"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder={strings.admin.healthReal.queryPlaceholder}
              />
              <Button
                type="submit"
                variant="outline"
                className="shrink-0 gap-1.5"
                disabled={searching || !effectiveProvider}
              >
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
              <ul className="max-h-56 space-y-1.5 overflow-y-auto">
                {results.map((candidate) => {
                  const isSelected = selected?.provider_id === candidate.provider_id;
                  return (
                    <li key={candidate.provider_id}>
                      <button
                        type="button"
                        onClick={() => chooseCandidate(candidate)}
                        aria-pressed={isSelected}
                        className={cn(
                          "flex w-full items-center gap-3 rounded-lg border px-3 py-2 text-start text-sm transition-colors",
                          isSelected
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
                        <span className="shrink-0 font-mono text-xs text-on-surface-variant">
                          {candidate.provider_id}
                        </span>
                        <span className="shrink-0 text-xs font-medium">
                          {strings.admin.healthReal.journey.useMatch}
                        </span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            </div>
          )}

          <div className="space-y-2">
            <Label htmlFor="journey-provider-id">{strings.admin.healthReal.journey.providerId}</Label>
            <div className="flex gap-2">
              <Input
                id="journey-provider-id"
                value={providerId}
                onChange={(event) => {
                  setProviderId(event.target.value);
                  setSelected(undefined);
                  onClear();
                }}
                placeholder={strings.admin.healthReal.journey.providerIdPlaceholder}
              />
              <Button
                type="button"
                variant="outline"
                className="shrink-0"
                disabled={!effectiveProvider || providerId.trim().length === 0}
                onClick={chooseTypedId}
              >
                {strings.admin.healthReal.journey.useProviderId}
              </Button>
            </div>
          </div>
        </>
      )}

      {error && (
        <p role="alert" className="text-sm text-error">
          {error}
        </p>
      )}
    </div>
  );
}
