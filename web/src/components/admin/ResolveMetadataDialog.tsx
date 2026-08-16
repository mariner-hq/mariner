import { useEffect, useState, type FormEvent } from "react";
import { Check, Loader2, Search } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Select } from "@/components/ui/Select";
import { EmptyState } from "@/components/ui/EmptyState";
import { useApplyProviderMetadata, useMetadataProviders, useSearchProvider } from "@/hooks/use-health";
import { isApiError } from "@/lib/api";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type MetadataCandidateResponse = components["schemas"]["MetadataCandidateResponse"];

/** Manual metadata resolve (the Health page's "Fix metadata" action).
 *
 *  The admin picks a provider, then either searches it (results are listed
 *  and one is selected) or types a provider id directly. "Apply metadata"
 *  fetches the entry by id on the backend and persists it — clearing
 *  `needs_review` — so the item leaves its health bucket. */
export function ResolveMetadataDialog({
  item,
  onClose,
}: {
  /** The item being fixed — a media-item id plus its current display label. */
  item: { id: string; label: string };
  onClose: () => void;
}) {
  const { data: providers = [], isPending: providersPending } = useMetadataProviders();
  const searchProvider = useSearchProvider();
  const applyProvider = useApplyProviderMetadata();

  const [provider, setProvider] = useState("");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<MetadataCandidateResponse[]>([]);
  const [searched, setSearched] = useState(false);
  const [providerId, setProviderId] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [applied, setApplied] = useState(false);

  // Preselect the first provider once the list arrives.
  useEffect(() => {
    if (!provider && providers.length > 0) setProvider(providers[0]);
  }, [providers, provider]);

  function runSearch(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = query.trim();
    if (!provider || !trimmed) return;
    setError(null);
    searchProvider.mutate(
      { itemId: item.id, provider, query: trimmed },
      {
        onSuccess: (candidates) => {
          setResults(candidates);
          setSearched(true);
        },
        onError: (err) => setError(isApiError(err) ? err.message : strings.common.unknownError),
      },
    );
  }

  function apply() {
    if (!provider || !providerId.trim()) return;
    setError(null);
    applyProvider.mutate(
      { itemId: item.id, provider, providerId: providerId.trim() },
      {
        onSuccess: () => setApplied(true),
        onError: (err) => setError(isApiError(err) ? err.message : strings.common.unknownError),
      },
    );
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
            ) : providers.length === 0 ? (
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
                options={providers.map((name) => ({ value: name, label: name }))}
                className="w-full"
              />
            )}
          </div>

          {providers.length > 0 && (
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
                  <Button type="submit" variant="outline" className="shrink-0 gap-1.5" disabled={searchProvider.isPending}>
                    {searchProvider.isPending ? (
                      <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                    ) : (
                      <Search className="h-4 w-4" aria-hidden="true" />
                    )}
                    {searchProvider.isPending ? strings.admin.healthReal.searching : strings.admin.healthReal.search}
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
                              "flex w-full items-center justify-between gap-3 rounded-lg border px-3 py-2 text-left text-sm transition-colors",
                              selected
                                ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                                : "border-outline-variant/30 bg-surface-container text-on-surface hover:border-accent-sea-glass",
                            )}
                          >
                            <span className="min-w-0">
                              <span className="block truncate font-medium">{candidate.title}</span>
                              <span className="block text-xs text-on-surface-variant">
                                {candidate.year ?? "—"} · {candidate.media_type}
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

          {providers.length > 0 && (
            <div className="flex justify-end gap-3 border-t border-outline-variant/30 pt-4">
              <Button variant="outline" onClick={onClose}>
                {strings.common.cancel}
              </Button>
              <Button
                variant="accent"
                onClick={apply}
                disabled={!providerId.trim() || applyProvider.isPending}
              >
                {applyProvider.isPending ? strings.admin.healthReal.applying : strings.admin.healthReal.apply}
              </Button>
            </div>
          )}
        </div>
      )}
    </Dialog>
  );
}
