import { useState, type FormEvent } from "react";
import { Search } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Textarea } from "@/components/ui/Textarea";
import {
  useCreateRequest,
  useRequestPreview,
  useRequestSearch,
  type MediaRequest,
  type MediaRequestCandidate,
} from "@/features/requests/hooks/use-requests";
import { ManualRequestForm } from "@/features/requests/components/ManualRequestForm";
import { RequestThumb } from "@/features/requests/components/RequestThumb";
import {
  isProviderUnavailable,
  mediaTypeLabel,
  providerErrorCopy,
  REQUEST_NOTE_MAX,
} from "@/features/requests/lib/request-utils";
import { formatProvider, formatTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

const MEDIA_TYPES = [
  { value: "movie", label: strings.requests.movies },
  { value: "tv", label: strings.requests.tvShows },
] as const;

/** Provider search → preview → request, with the provider-unavailable manual
 *  fallback. The dialog is mounted only while open, so its draft state resets
 *  on close. */
export function RequestDialog({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  onCreated: (request: MediaRequest) => void;
}) {
  const [mediaType, setMediaType] = useState<string>("movie");
  const [typedQuery, setTypedQuery] = useState("");
  const [submittedQuery, setSubmittedQuery] = useState("");
  const [selected, setSelected] = useState<MediaRequestCandidate | null>(null);
  const [note, setNote] = useState("");

  const search = useRequestSearch(mediaType, submittedQuery);
  const preview = useRequestPreview(
    selected
      ? {
          provider: selected.provider,
          providerId: selected.provider_id,
          mediaType: selected.media_type,
        }
      : null,
  );
  const create = useCreateRequest();

  const searchUnavailable = search.isError && isProviderUnavailable(search.error);
  const previewUnavailable = preview.isError && isProviderUnavailable(preview.error);
  const createUnavailable = create.isError && isProviderUnavailable(create.error);
  const showManual = searchUnavailable || previewUnavailable || createUnavailable;
  const providerFailure = search.isError
    ? search.error
    : preview.isError
      ? preview.error
      : create.isError
        ? create.error
        : null;

  function runSearch(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const text = typedQuery.trim();
    if (text.length < 2) return;
    create.reset();
    setSelected(null);
    setSubmittedQuery(text);
  }

  function selectCandidate(candidate: MediaRequestCandidate) {
    create.reset();
    setNote("");
    setSelected(candidate);
  }

  function submitProvider() {
    if (!selected || !preview.data || create.isPending) return;
    create.mutate(
      {
        provider: selected.provider,
        provider_id: selected.provider_id,
        media_type: selected.media_type,
        note: note.trim() || null,
      },
      {
        onSuccess: (request) => {
          onCreated(request);
          onClose();
        },
      },
    );
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={strings.requests.dialogTitle}
      description={strings.requests.dialogBody}
      className="max-h-[85vh] max-w-2xl overflow-y-auto"
    >
      {showManual ? (
        <div className="space-y-4">
          <div
            role="alert"
            className="space-y-1 rounded-lg border border-warning/30 bg-warning/10 p-3"
          >
            <p className="font-medium text-on-surface">
              {strings.requests.providerUnavailableTitle}
            </p>
            <p className="text-sm text-on-surface-variant">
              {strings.requests.providerUnavailableBody}
            </p>
            {providerFailure && (
              <p className="text-xs text-on-surface-variant">
                {providerErrorCopy(providerFailure)}
              </p>
            )}
          </div>
          <ManualRequestForm
            key={selected?.provider_id ?? "manual"}
            initialTitle={selected?.title ?? typedQuery.trim()}
            onCreated={(request) => {
              onCreated(request);
              onClose();
            }}
            onCancel={onClose}
          />
        </div>
      ) : (
        <div className="space-y-5">
          <div className="space-y-2">
            <Label>{strings.requests.mediaType}</Label>
            <div role="group" aria-label={strings.requests.mediaType} className="flex gap-2">
              {MEDIA_TYPES.map((option) => (
                <Button
                  key={option.value}
                  type="button"
                  size="sm"
                  variant={mediaType === option.value ? "accent" : "outline"}
                  aria-pressed={mediaType === option.value}
                  onClick={() => {
                    setMediaType(option.value);
                    setSelected(null);
                    setSubmittedQuery("");
                    create.reset();
                  }}
                >
                  {option.label}
                </Button>
              ))}
            </div>
          </div>

          <form className="space-y-2" onSubmit={runSearch}>
            <Label htmlFor="request-search">{strings.requests.searchLabel}</Label>
            <div className="flex gap-2">
              <Input
                id="request-search"
                type="search"
                value={typedQuery}
                onChange={(event) => setTypedQuery(event.target.value)}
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

          {search.isError && (
            <p role="alert" className="text-sm text-error">
              {providerErrorCopy(search.error)}
            </p>
          )}

          {search.isSuccess && search.data.length === 0 && submittedQuery && (
            <div className="rounded-lg border border-outline-variant/30 bg-surface-container p-4">
              <p className="font-medium text-on-surface">{strings.requests.noResultsTitle}</p>
              <p className="text-sm text-on-surface-variant">{strings.requests.noResultsBody}</p>
            </div>
          )}

          {search.isSuccess && search.data.length > 0 && (
            <div className="space-y-1.5">
              <p className="text-label-md uppercase tracking-wider text-on-surface-variant">
                {strings.requests.results}
              </p>
              <ul className="max-h-56 space-y-1.5 overflow-y-auto">
                {search.data.map((candidate) => {
                  const active = selected?.provider_id === candidate.provider_id;
                  return (
                    <li key={`${candidate.provider}:${candidate.provider_id}`}>
                      <button
                        type="button"
                        onClick={() => selectCandidate(candidate)}
                        aria-pressed={active}
                        className={cn(
                          "flex w-full items-center justify-between gap-3 rounded-lg border px-3 py-2 text-left text-sm transition-colors",
                          active
                            ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                            : "border-outline-variant/30 bg-surface-container text-on-surface hover:border-accent-sea-glass",
                        )}
                      >
                        <span className="min-w-0">
                          <span className="block truncate font-medium">
                            {candidate.title}
                            {candidate.year != null && (
                              <span className="ml-1 font-normal text-on-surface-variant">
                                ({candidate.year})
                              </span>
                            )}
                          </span>
                          <span className="block text-xs text-on-surface-variant">
                            {formatProvider(candidate.provider)}
                          </span>
                        </span>
                        <Badge variant="outline">
                          {mediaTypeLabel(candidate.media_type) ?? candidate.media_type}
                        </Badge>
                      </button>
                    </li>
                  );
                })}
              </ul>
            </div>
          )}

          {selected && (
            <div className="space-y-3 rounded-lg border border-outline-variant/30 bg-surface-container p-4">
              {preview.isFetching ? (
                <p className="text-sm text-on-surface-variant">{strings.requests.previewLoading}</p>
              ) : preview.isError ? (
                <div className="space-y-2">
                  <p role="alert" className="text-sm text-error">
                    {providerErrorCopy(preview.error)}
                  </p>
                  <Button type="button" variant="outline" size="sm" onClick={() => void preview.refetch()}>
                    {strings.requests.retry}
                  </Button>
                </div>
              ) : preview.data ? (
                <>
                  <div className="flex gap-3">
                    <RequestThumb
                      src={preview.data.poster_url}
                      title={preview.data.title}
                      className="h-24 w-16"
                    />
                    <div className="min-w-0 space-y-1">
                      <p className="font-medium text-on-surface">
                        {preview.data.title}
                        {preview.data.year != null && (
                          <span className="ml-1 font-normal text-on-surface-variant">
                            ({preview.data.year})
                          </span>
                        )}
                      </p>
                      <p className="text-xs text-on-surface-variant">
                        {[
                          formatProvider(preview.data.provider),
                          mediaTypeLabel(preview.data.media_type),
                          preview.data.runtime_minutes != null
                            ? formatTime(preview.data.runtime_minutes * 60)
                            : null,
                          preview.data.content_rating,
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </p>
                      {preview.data.overview && (
                        <p className="line-clamp-4 text-sm text-on-surface-variant">
                          {preview.data.overview}
                        </p>
                      )}
                    </div>
                  </div>
                  <div className="space-y-2">
                    <Label htmlFor="request-note">{strings.requests.note}</Label>
                    <Textarea
                      id="request-note"
                      value={note}
                      onChange={(event) => setNote(event.target.value)}
                      placeholder={strings.requests.notePlaceholder}
                      maxLength={REQUEST_NOTE_MAX}
                    />
                  </div>
                  {create.isError && (
                    <p role="alert" className="text-sm text-error">
                      {providerErrorCopy(create.error)}
                    </p>
                  )}
                  <div className="flex justify-end gap-3">
                    <Button type="button" variant="ghost" onClick={onClose}>
                      {strings.common.cancel}
                    </Button>
                    <Button
                      type="button"
                      variant="accent"
                      onClick={submitProvider}
                      disabled={create.isPending}
                    >
                      {create.isPending ? strings.requests.sending : strings.requests.send}
                    </Button>
                  </div>
                </>
              ) : null}
            </div>
          )}
        </div>
      )}
    </Dialog>
  );
}
