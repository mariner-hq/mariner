import { useId, useMemo, useState } from "react";
import { CheckCircle2, Download, FileVideo } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Select } from "@/components/ui/Select";
import { useDownloadOptions, useRequestDownload } from "@/hooks/use-downloads";
import { useTechnicalInfo } from "@/hooks/use-items";
import { useToast } from "@/components/ui/use-toast";
import { useSubtitleTracks } from "@/features/subtitles/hooks/use-subtitles";
import { explainPlaybackMode } from "@/features/player/lib/direct-play";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { displayLanguage, formatBytes } from "@/lib/format";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ItemSummaryResponse = components["schemas"]["ItemSummaryResponse"];

export interface DownloadDialogProps {
  /** The target item — required, so the dialog can never render title-less. */
  item: ItemSummaryResponse;
  onClose: () => void;
  onStarted?: () => void;
}

/** Download dialog — one layout, two intents: save the source file as-is, or
 *  prepare a playable copy. Quality is always visible; codecs and burn-in live
 *  behind "More options". */
export function DownloadDialog({ item, onClose, onStarted }: DownloadDialogProps) {
  const options = useDownloadOptions(item.id);
  const tracks = useSubtitleTracks(item.id, true);
  const technical = useTechnicalInfo(item.id);
  const request = useRequestDownload(item.id);
  const toast = useToast();
  const [mode, setMode] = useState<"original" | "copy">("copy");
  const [tier, setTier] = useState<string | null>(null);
  const [codec, setCodec] = useState<string | null>(null);
  const [subtitleTrackId, setSubtitleTrackId] = useState<string | null>(null);
  const [hdr, setHdr] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);
  const hdrHintId = useId();

  // A detached <video> is enough for the canPlayType recommendation probe.
  const probe = useMemo(
    () => (typeof document === "undefined" ? null : document.createElement("video")),
    [],
  );
  const explanation = useMemo(
    () => explainPlaybackMode(probe, technical.data?.summary ?? null),
    [probe, technical.data],
  );
  const originalRecommended = explanation.mode === "direct";

  const availableTiers = options.data?.tiers ?? [];
  const availableCodecs = options.data?.codecs ?? [];
  const original = options.data?.original ?? null;

  const tierOptions = availableTiers.map((available) => ({
    value: available.name,
    label: strings.downloads.tierOption(
      available.name,
      available.width,
      available.height,
      available.video_bitrate_kbps,
    ),
  }));
  const effectiveTier =
    tier != null && tierOptions.some((option) => option.value === tier)
      ? tier
      : (tierOptions.find((option) => option.value === "720p")?.value ?? tierOptions.at(0)?.value ?? "");
  const codecOptions = availableCodecs.map((supported) => ({
    value: supported.video_codec,
    label:
      supported.video_codec === "h264"
        ? strings.downloads.codecH264
        : strings.downloads.codecOther(supported.label),
  }));
  const effectiveCodec =
    codec != null && codecOptions.some((option) => option.value === codec)
      ? codec
      : (codecOptions.at(0)?.value ?? "h264");

  const hardwareCodec = availableCodecs.find(
    (supported) => supported.video_codec === effectiveCodec,
  )?.hardware;
  const hdrKind: "hdr" | "tenbit" = technical.data?.source_hdr ? "hdr" : "tenbit";
  const hdrEligible =
    options.data?.hdr_available === true &&
    Boolean(technical.data?.source_hdr || technical.data?.high_bit_depth) &&
    (effectiveCodec === "hevc" || effectiveCodec === "av1");

  const subtitleOptions = [
    { value: "", label: strings.downloads.subtitlesNone },
    ...(tracks.data ?? [])
      .filter((track) => track.servable || track.burnable)
      .map((track) => {
        const label = track.language
          ? (displayLanguage(track.language) ?? track.language)
          : (track.title ?? track.format);
        return {
          value: track.id,
          label:
            track.burnable && !track.servable
              ? `${label} · ${strings.player.subtitleBurnIn}`
              : label,
        };
      }),
  ];

  const closeOnSuccess = () => {
    onStarted?.();
    toast.show(strings.downloads.startedToast, {
      label: strings.downloads.viewDownloads,
      onClick: () => window.location.assign("/downloads"),
    });
    onClose();
  };

  const startCopy = () => {
    request.mutate(
      { tier: effectiveTier, videoCodec: effectiveCodec, subtitleTrackId, hdr: hdr && hdrEligible },
      { onSuccess: closeOnSuccess },
    );
  };

  const saveOriginal = () => {
    toast.show(strings.downloads.originalToast, {
      label: strings.downloads.viewDownloads,
      onClick: () => window.location.assign("/downloads"),
    });
    window.location.assign(`/api/v1/items/${item.id}/download/original`);
    onClose();
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={strings.downloads.dialogTitle}
    >
      <p className="text-sm font-medium text-on-surface">{itemDisplayTitle(item)}</p>
      <p className="mt-1 text-xs text-on-surface-variant">{strings.downloads.dialogBody}</p>

      <div className="mt-5 space-y-3">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <button
            type="button"
            onClick={() => setMode("original")}
            aria-pressed={mode === "original"}
            className={`rounded-xl border p-3 text-start transition-colors ${
              mode === "original"
                ? "border-accent-sea-glass bg-accent-sea-glass/10"
                : "border-outline-variant/40 hover:bg-surface-container"
            }`}
          >
            <span className="flex items-center gap-2 text-sm font-medium text-on-surface">
              <FileVideo className="h-4 w-4" aria-hidden="true" />
              {strings.downloads.downloadOriginal}
              {originalRecommended && (
                <span className="ms-auto text-label-sm text-accent-sea-glass">
                  {strings.downloads.recommended}
                </span>
              )}
            </span>
            <span className="mt-1 block text-label-md text-on-surface-variant">
              {original
                ? `${original.filename} · ${formatBytes(original.size_bytes)}`
                : strings.downloads.originalUnknown}
            </span>
            <span className="mt-1 block text-label-sm text-on-surface-variant">
              {strings.downloads.originalNote}
            </span>
          </button>

          <button
            type="button"
            onClick={() => setMode("copy")}
            aria-pressed={mode === "copy"}
            className={`rounded-xl border p-3 text-start transition-colors ${
              mode === "copy"
                ? "border-accent-sea-glass bg-accent-sea-glass/10"
                : "border-outline-variant/40 hover:bg-surface-container"
            }`}
          >
            <span className="flex items-center gap-2 text-sm font-medium text-on-surface">
              <Download className="h-4 w-4" aria-hidden="true" />
              {strings.downloads.downloadCopy}
              {!originalRecommended && (
                <span className="ms-auto text-label-sm text-accent-sea-glass">
                  {strings.downloads.recommended}
                </span>
              )}
            </span>
            <span className="mt-1 block text-label-md text-on-surface-variant">
              {strings.downloads.copyNote}
            </span>
          </button>
        </div>

        {mode === "original" ? (
          <Button variant="accent" className="w-full gap-2" onClick={saveOriginal}>
            <Download className="h-4 w-4" aria-hidden="true" />
            {strings.downloads.saveOriginal}
          </Button>
        ) : (
          <>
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
                disabled={options.isLoading || request.isPending}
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
                  disabled={request.isPending}
                  className="w-full"
                />
              </div>
            )}

            <button
              type="button"
              onClick={() => setMoreOpen((open) => !open)}
              aria-expanded={moreOpen}
              className="text-label-md text-accent-sea-glass hover:underline"
            >
              {strings.downloads.moreOptions}
            </button>

            {hdrEligible && (
              <label className="flex items-center justify-between gap-3 rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-sm">
                <span>
                  <span className="block font-medium text-on-surface">
                    {hdrKind === "hdr" ? strings.player.hdr : strings.player.tenBit}
                  </span>
                  <span id={hdrHintId} className="block text-label-sm text-on-surface-variant">
                    {strings.downloads.hdrHint}
                  </span>
                </span>
                <input
                  type="checkbox"
                  checked={hdr}
                  onChange={(event) => setHdr(event.target.checked)}
                  disabled={request.isPending}
                  aria-label={hdrKind === "hdr" ? strings.player.hdr : strings.player.tenBit}
                  aria-describedby={hdrHintId}
                  className="h-4 w-4 accent-accent-sea-glass"
                />
              </label>
            )}

            {hardwareCodec === true && (
              <p className="text-label-sm text-accent-sea-glass">{strings.downloads.hardwareNote}</p>
            )}

            {moreOpen && codecOptions.length > 1 && (
              <div className="space-y-2">
                <label
                  htmlFor="dl-codec"
                  className="block text-label-md uppercase tracking-wider text-on-surface-variant"
                >
                  {strings.downloads.codec}
                </label>
                <Select
                  id="dl-codec"
                  value={effectiveCodec}
                  onChange={(event) => setCodec(event.target.value)}
                  options={codecOptions}
                  disabled={request.isPending}
                  className="w-full"
                />
                {effectiveCodec !== "h264" && (
                  <p className="text-label-sm text-warning">{strings.downloads.codecWarning}</p>
                )}
              </div>
            )}

            <Button
              variant="accent"
              className="w-full gap-2"
              onClick={startCopy}
              disabled={request.isPending || tierOptions.length === 0}
            >
              {request.isSuccess ? (
                <>
                  <CheckCircle2 className="h-4 w-4" aria-hidden="true" />
                  {strings.downloads.complete}
                </>
              ) : request.isPending ? (
                strings.downloads.starting
              ) : (
                <>
                  <Download className="h-4 w-4" aria-hidden="true" />
                  {strings.downloads.start}
                </>
              )}
            </Button>
          </>
        )}

        {options.isError && (
          <p role="alert" className="text-label-md text-error">
            {strings.downloads.optionsFailed}
          </p>
        )}
        {tracks.isError && (
          <p role="alert" className="text-label-md text-error">
            {strings.downloads.tracksFailed}
          </p>
        )}
        {request.isError && (
          <p role="alert" className="text-label-md text-error">
            {isApiError(request.error) ? apiErrorMessage(request.error) : strings.downloads.failed}
          </p>
        )}
      </div>
    </Dialog>
  );
}
