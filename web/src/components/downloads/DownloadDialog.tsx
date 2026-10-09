import { useEffect, useMemo, useRef, useState } from "react";
import { CheckCircle2, Download } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Select } from "@/components/ui/Select";
import { useDownloadTiers, useRequestDownload } from "@/hooks/use-downloads";
import { useSubtitleTracks } from "@/features/subtitles/hooks/use-subtitles";
import { displayLanguage } from "@/lib/format";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];

export interface DownloadDialogProps {
  /** The target item — required, so the dialog can never render title-less. */
  item: ItemResponse;
  /** The item's display label (show-anchored for episodes). Defaults to the
   *  item's own title. */
  itemLabel?: string;
  onClose: () => void;
  onStarted?: () => void;
}

/**
 * Download dialog — pick a quality tier (from the item's source-aware ladder)
 * and, optionally, one of the item's existing subtitle tracks to burn in. The
 * subtitle is chosen from tracks already available for the item — never
 * fetched from a provider here. The request transcodes and caches server-side.
 */
export function DownloadDialog({ item, itemLabel, onClose, onStarted }: DownloadDialogProps) {
  const tiers = useDownloadTiers(item.id);
  const tracks = useSubtitleTracks(item.id, true);
  const request = useRequestDownload(item.id);
  const [tier, setTier] = useState<string | null>(null);
  const [subtitleTrackId, setSubtitleTrackId] = useState<string | null>(null);

  const tierOptions = useMemo(
    () =>
      (tiers.data?.tiers ?? []).map((available) => ({
        value: available.name,
        label: strings.downloads.tierOption(
          available.name,
          available.width,
          available.height,
          available.video_bitrate_kbps,
        ),
      })),
    [tiers.data],
  );

  // The effective tier is derived: the user's pick when still valid,
  // else 720p, else the first available rung — never synchronized via an
  // effect.
  const effectiveTier = useMemo(() => {
    if (tier != null && tierOptions.some((option) => option.value === tier)) {
      return tier;
    }
    return (
      tierOptions.find((option) => option.value === "720p")?.value ?? tierOptions.at(0)?.value ?? ""
    );
  }, [tier, tierOptions]);

  const subtitleOptions = useMemo(
    () => [
      { value: "", label: strings.downloads.subtitlesNone },
      ...(tracks.data ?? [])
        .filter((track) => track.servable)
        .map((track) => ({
          value: track.id,
          label: track.language
            ? (displayLanguage(track.language) ?? track.language)
            : (track.title ?? track.format),
        })),
    ],
    [tracks.data],
  );

  // On success, hold the check briefly then close. Latest-callback refs keep
  // the timer from restarting on every parent render.
  const done = request.isSuccess;
  const onCloseRef = useRef(onClose);
  const onStartedRef = useRef(onStarted);
  useEffect(() => {
    onCloseRef.current = onClose;
    onStartedRef.current = onStarted;
  });
  useEffect(() => {
    if (!done) return;
    onStartedRef.current?.();
    const timeout = window.setTimeout(() => onCloseRef.current(), 1_400);
    return () => window.clearTimeout(timeout);
  }, [done]);

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={strings.downloads.dialogTitle}
    >
      <p className="text-sm font-medium text-on-surface">{itemLabel ?? itemDisplayTitle(item)}</p>
      <p className="mt-1 text-xs text-on-surface-variant">{strings.downloads.dialogBody}</p>

      <div className="mt-5 space-y-4">
        <div className="space-y-2">
          <label
            htmlFor="dl-quality"
            className="block text-label-md uppercase tracking-wider text-on-surface-variant"
          >
            {strings.downloads.quality}
          </label>
          <Select
            id="dl-quality"
            value={effectiveTier}
            onChange={(event) => setTier(event.target.value)}
            options={tierOptions}
            disabled={tiers.isLoading || done}
            className="w-full"
          />
        </div>

        {subtitleOptions.length > 1 && (
          <div className="space-y-2">
            <label
              htmlFor="dl-subtitles"
              className="block text-label-md uppercase tracking-wider text-on-surface-variant"
            >
              {strings.downloads.subtitleTrack}
            </label>
            <Select
              id="dl-subtitles"
              value={subtitleTrackId ?? ""}
              onChange={(event) => setSubtitleTrackId(event.target.value || null)}
              options={subtitleOptions}
              disabled={done}
              className="w-full"
            />
          </div>
        )}

        <Button
          variant="accent"
          className="w-full gap-2"
          onClick={() => request.mutate({ tier: effectiveTier, subtitleTrackId })}
          disabled={request.isPending || done || tierOptions.length === 0}
        >
          {done ? (
            <>
              <CheckCircle2 className="h-4 w-4" aria-hidden="true" />
              {strings.downloads.complete}
            </>
          ) : request.isPending ? (
            strings.downloads.downloading
          ) : (
            <>
              <Download className="h-4 w-4" aria-hidden="true" />
              {strings.downloads.start}
            </>
          )}
        </Button>
        {tiers.isError && (
          <p role="alert" className="text-label-md text-error">
            {strings.downloads.optionsFailed}
          </p>
        )}
        {request.isError && (
          <p role="alert" className="text-label-md text-error">
            {strings.downloads.failed}
          </p>
        )}
      </div>
    </Dialog>
  );
}
