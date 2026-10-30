import { useState } from "react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Label } from "@/components/ui/Label";
import { Textarea } from "@/components/ui/Textarea";
import { ManualRequestForm } from "@/features/requests/components/ManualRequestForm";
import { ArtImage } from "@/components/ui/ArtImage";
import {
  useCreateRequest,
  type MediaRequest,
  type MediaRequestCandidate,
} from "@/features/requests/hooks/use-requests";
import {
  isProviderUnavailable,
  mediaTypeLabel,
  providerErrorCopy,
  REQUEST_NOTE_MAX,
} from "@/features/requests/lib/request-utils";
import { strings } from "@/lib/strings";

/** The small note/send composer for one selected explore result. Closing it
 *  only closes the composer — the search and result grid stay on the page. */
export function RequestComposerDialog({
  candidate,
  onClose,
  onCreated,
}: {
  candidate: MediaRequestCandidate;
  onClose: () => void;
  onCreated: (request: MediaRequest) => void;
}) {
  const create = useCreateRequest();
  const [note, setNote] = useState("");
  const mediaType = mediaTypeLabel(candidate.media_type) ?? candidate.media_type;
  const showManual = create.isError && isProviderUnavailable(create.error);

  function submit() {
    if (create.isPending) return;
    create.mutate(
      {
        provider: candidate.provider,
        provider_id: candidate.provider_id,
        media_type: candidate.media_type,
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
      title={showManual ? strings.requests.providerUnavailableTitle : strings.requests.composerTitle}
      description={
        showManual
          ? strings.requests.providerUnavailableBody
          : strings.requests.composerBody
      }
      className="max-h-[85vh] max-w-lg overflow-y-auto"
    >
      {showManual ? (
        <div className="space-y-4">
          <p role="alert" className="rounded-lg border border-warning/30 bg-warning/10 p-3 text-sm text-on-surface-variant">
            {strings.requests.providerError}
          </p>
          <ManualRequestForm
            initialTitle={candidate.title}
            onCreated={(request) => {
              onCreated(request);
              onClose();
            }}
            onCancel={onClose}
          />
        </div>
      ) : (
        <div className="space-y-5">
          <div className="flex gap-3 rounded-lg border border-outline-variant/30 bg-surface-container p-3">
            <ArtImage
              src={candidate.poster_url}
              alt={candidate.title}
              className="h-28 w-[4.7rem] shrink-0 rounded-lg object-cover"
            />
            <div className="min-w-0 space-y-1.5">
              <h3 className="font-medium text-on-surface">
                {candidate.title}
                {candidate.year != null && (
                  <span className="ml-1 font-normal text-on-surface-variant">
                    ({candidate.year})
                  </span>
                )}
              </h3>
              <div className="flex flex-wrap items-center gap-1.5">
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
              {candidate.overview && (
                <p className="line-clamp-5 text-sm text-on-surface-variant">
                  {candidate.overview}
                </p>
              )}
            </div>
          </div>

          {candidate.in_library && (
            <p className="text-sm text-on-surface-variant">{strings.requests.alreadyInLibrary}</p>
          )}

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
              onClick={submit}
              disabled={create.isPending}
            >
              {create.isPending ? strings.requests.sending : strings.requests.send}
            </Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}
