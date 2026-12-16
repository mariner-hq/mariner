import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { useMetadataProviders } from "@/hooks/use-health";
import { strings } from "@/lib/strings";
import { useEnqueueEnrichment } from "../hooks/use-pending-enrichment";
import {
  displayTitle,
  rowKey,
  rowKind,
  type MatchDraft,
  type PendingRow,
} from "../lib/media-health";
import { MatchStep } from "./MatchStep";

export function ApplyJourneyDialog({
  targets,
  onClose,
  onQueued,
}: {
  targets: readonly PendingRow[];
  onClose: () => void;
  onQueued: (jobId: string) => void;
}) {
  const providers = useMetadataProviders();
  const enqueue = useEnqueueEnrichment();
  const [index, setIndex] = useState(0);
  const [review, setReview] = useState(false);
  const [discardPrompt, setDiscardPrompt] = useState(false);
  const [drafts, setDrafts] = useState<Record<string, MatchDraft>>({});
  const [error, setError] = useState<string | null>(null);

  if (targets.length === 0) return null;

  const current = targets[index];
  const draftList = Object.values(drafts);
  const draftCount = draftList.length;

  function storeDraft(draft: MatchDraft) {
    setDrafts((current) => ({ ...current, [rowKey(draft.row)]: draft }));
  }

  function removeDraft(row: PendingRow) {
    setDrafts((current) => {
      const next = { ...current };
      delete next[rowKey(row)];
      return next;
    });
  }

  function editDraft(row: PendingRow) {
    const targetIndex = targets.findIndex((target) => rowKey(target) === rowKey(row));
    if (targetIndex >= 0) {
      setIndex(targetIndex);
      setReview(false);
    }
  }

  function next() {
    if (index < targets.length - 1) {
      setIndex(index + 1);
    } else {
      setReview(true);
    }
  }

  function back() {
    if (review) {
      setReview(false);
      setIndex(Math.max(0, targets.length - 1));
    } else {
      setIndex((value) => Math.max(0, value - 1));
    }
  }

  function requestClose() {
    if (draftCount > 0) {
      setDiscardPrompt(true);
      return;
    }
    onClose();
  }

  function submit() {
    const selected = draftList
      .filter((draft) => draft.provider.trim() && draft.providerId.trim())
      .map((draft) => ({
        kind: rowKind(draft.row),
        id: draft.row.id,
        provider: draft.provider,
        provider_id: draft.providerId,
      }));
    if (selected.length === 0) return;
    setError(null);
    enqueue.mutate(
      { mode: "apply", targets: selected },
      {
        onSuccess: (data) => onQueued(data.job_id),
        onError: () => setError(strings.admin.healthReal.journey.applyFailed),
      },
    );
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) requestClose();
      }}
      title={strings.admin.healthReal.journey.title}
      description={
        review
          ? strings.admin.healthReal.journey.reviewTitle
          : strings.admin.healthReal.journey.step(index + 1, targets.length)
      }
      className="max-w-2xl"
    >
      {discardPrompt ? (
        <div className="space-y-4">
          <div>
            <p className="font-medium text-on-surface">{strings.admin.healthReal.journey.discardTitle}</p>
            <p className="mt-1 text-sm text-on-surface-variant">
              {strings.admin.healthReal.journey.discardBody}
            </p>
          </div>
          <div className="flex justify-end gap-3">
            <Button variant="ghost" onClick={() => setDiscardPrompt(false)}>
              {strings.admin.healthReal.journey.keepEditing}
            </Button>
            <Button variant="destructive" onClick={onClose}>
              {strings.admin.healthReal.journey.discard}
            </Button>
          </div>
        </div>
      ) : review ? (
        <div className="space-y-4">
          <div>
            <p className="font-medium text-on-surface">{strings.admin.healthReal.journey.reviewTitle}</p>
            <p className="mt-1 text-sm text-on-surface-variant">
              {strings.admin.healthReal.journey.reviewBody}
            </p>
          </div>
          {draftList.length === 0 ? (
            <p className="text-sm text-on-surface-variant">{strings.admin.healthReal.journey.empty}</p>
          ) : (
            <ul className="max-h-64 space-y-1.5 overflow-y-auto">
              {draftList.map((draft) => (
                <li
                  key={rowKey(draft.row)}
                  className="flex items-start justify-between gap-3 rounded-lg border border-outline-variant/30 bg-surface-container p-3"
                >
                  <div className="min-w-0">
                    <p className="truncate text-sm font-medium text-on-surface">
                      {displayTitle(draft.row)}
                    </p>
                    <p className="mt-0.5 truncate text-xs text-on-surface-variant">
                      {draft.provider} · {draft.candidate?.title ?? draft.providerId}
                      {draft.candidate?.year != null ? ` (${draft.candidate.year})` : ""}
                    </p>
                  </div>
                  <div className="flex shrink-0 gap-1">
                    <Button variant="ghost" size="sm" onClick={() => editDraft(draft.row)}>
                      {strings.admin.healthReal.journey.edit}
                    </Button>
                    <Button variant="ghost" size="sm" onClick={() => removeDraft(draft.row)}>
                      {strings.admin.healthReal.journey.remove}
                    </Button>
                  </div>
                </li>
              ))}
            </ul>
          )}
          {error && (
            <p role="alert" className="text-sm text-error">
              {error}
            </p>
          )}
          <div className="flex flex-wrap justify-end gap-3 border-t border-outline-variant/30 pt-4">
            <Button variant="ghost" onClick={back}>
              {strings.admin.healthReal.journey.back}
            </Button>
            <Button
              variant="accent"
              onClick={submit}
              disabled={enqueue.isPending || draftCount === 0}
            >
              {enqueue.isPending
                ? strings.admin.healthReal.autoMatch.starting
                : strings.admin.healthReal.journey.apply(draftCount)}
            </Button>
          </div>
        </div>
      ) : (
        <div className="space-y-4">
          <div className="rounded-lg border border-outline-variant/30 bg-surface-container p-3">
            <p className="truncate text-sm font-medium text-on-surface">{displayTitle(current)}</p>
            <p className="mt-0.5 truncate text-xs text-on-surface-variant">
              <bdi dir="ltr">{current.path ?? strings.common.none}</bdi> · {current.library_name}
            </p>
          </div>

          <MatchStep
            key={rowKey(current)}
            target={current}
            providers={providers.data}
            providersPending={providers.isPending}
            draft={drafts[rowKey(current)]}
            onUse={storeDraft}
            onClear={() => removeDraft(current)}
          />

          {error && (
            <p role="alert" className="text-sm text-error">
              {error}
            </p>
          )}

          <div className="flex flex-wrap items-center justify-end gap-2 border-t border-outline-variant/30 pt-4">
            <Button variant="ghost" onClick={back} disabled={index === 0}>
              {strings.admin.healthReal.journey.back}
            </Button>
            <Button variant="ghost" onClick={next}>
              {strings.admin.healthReal.journey.skip}
            </Button>
            <Button variant="outline" onClick={next}>
              {strings.admin.healthReal.journey.next}
            </Button>
            <Button
              variant="accent"
              onClick={() => setReview(true)}
              disabled={draftCount === 0}
            >
              {strings.admin.healthReal.journey.review(draftCount)}
            </Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}
