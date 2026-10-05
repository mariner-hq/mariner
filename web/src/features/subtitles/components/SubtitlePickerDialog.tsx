import { useState } from "react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { isApiError } from "@/lib/api";
import { displayLanguage, languageFlag } from "@/lib/format";
import { strings } from "@/lib/strings";
import {
  useDownloadSubtitle,
  usePreviewSubtitle,
  useSearchSubtitles,
  useSubtitleTracks,
} from "../hooks/use-subtitles";

export interface SubtitlePickerDialogProps {
  itemId: string;
  /** The item's display title — the dialog's accessible description. */
  itemTitle: string;
  /** The item's probed frame rate, shown in the header and used for the
   *  "perfect match" tag. */
  itemFps?: number | null;
  open: boolean;
  onClose: () => void;
}

function trackLabel(language: string | null | undefined, title: string | null | undefined): string {
  return title ?? displayLanguage(language) ?? language ?? strings.player.default;
}

/** Compact download count (1234 → "1.2k"). */
function formatCount(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return String(n);
}

/**
 * Subtitle picker modal (opened from the item-detail actions row, like the
 * artwork picker): the tracks already available for an item, plus an on-demand
 * provider search whose results can be previewed and downloaded. Downloading
 * is a user action only (never automatic). Playback selection stays in the
 * player.
 */
export function SubtitlePickerDialog({
  itemId,
  itemTitle,
  itemFps,
  open,
  onClose,
}: SubtitlePickerDialogProps) {
  const tracks = useSubtitleTracks(itemId, open);
  const search = useSearchSubtitles(itemId);
  const download = useDownloadSubtitle(itemId);
  const preview = usePreviewSubtitle(itemId);
  const [previewKey, setPreviewKey] = useState<string | null>(null);

  const candidates = search.data ?? [];
  const searchErrorCode = isApiError(search.error) ? search.error.code : null;
  const searchMessage =
    searchErrorCode === "not_found"
      ? strings.subtitles.noneFound
      : searchErrorCode === "unprocessable_entity"
        ? strings.subtitles.disabled
        : strings.subtitles.searchFailed;

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
      title={strings.subtitles.heading}
      description={itemFps != null ? `${itemTitle} · ${itemFps} fps` : itemTitle}
      className="max-w-2xl"
    >
      <div className="max-h-[70vh] space-y-4 overflow-y-auto pr-1">
        <div className="flex items-center justify-between gap-3">
          <h3 className="text-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.subtitles.available}
          </h3>
          <Button variant="outline" onClick={() => search.mutate()} disabled={search.isPending}>
            {search.isPending ? strings.subtitles.searching : strings.subtitles.findOnline}
          </Button>
        </div>

        {tracks.data && tracks.data.length > 0 ? (
          <ul className="space-y-1">
            {tracks.data.map((track) => (
              <li
                key={track.id}
                className="flex flex-wrap items-center gap-2 rounded-lg bg-surface-container px-3 py-2 text-sm text-on-surface"
              >
                <span className="truncate">{trackLabel(track.language, track.title)}</span>
                {track.language && (
                  <span className="text-xs text-on-surface-variant">{track.language}</span>
                )}
                <Badge variant="muted">{track.format}</Badge>
                {track.forced && <Badge variant="muted">{strings.subtitles.forced}</Badge>}
                {track.hearing_impaired && <Badge variant="muted">{strings.subtitles.sdH}</Badge>}
                {!track.servable && (
                  <span className="text-xs text-on-surface-variant">
                    {strings.subtitles.notSupported}
                  </span>
                )}
              </li>
            ))}
          </ul>
        ) : (
          <p className="text-body-md text-on-surface-variant">{strings.subtitles.none}</p>
        )}

        {search.isError && (
          <p
            role={searchErrorCode === "not_found" ? "status" : "alert"}
            className={
              searchErrorCode === "not_found"
                ? "text-label-md text-on-surface-variant"
                : "text-label-md text-error"
            }
          >
            {searchMessage}
          </p>
        )}

        {candidates.length > 0 && (
          <ul className="max-h-72 space-y-1 overflow-y-auto pr-1">
            {candidates.map((candidate) => {
              const key = `${candidate.provider}:${candidate.provider_file_id}`;
              const busy =
                download.isPending &&
                download.variables.provider_file_id === candidate.provider_file_id;
              const downloads =
                candidate.downloads != null
                  ? `${formatCount(candidate.downloads)} ${strings.subtitles.downloads}`
                  : null;
              const meta = [
                downloads,
                candidate.fps != null ? `${candidate.fps} ${strings.subtitles.fps}` : null,
                candidate.year != null ? String(candidate.year) : null,
                candidate.uploader,
              ]
                .filter((part): part is string => part != null && part.length > 0)
                .join(" · ");
              const perfect =
                itemFps != null &&
                candidate.fps != null &&
                Math.abs(candidate.fps - itemFps) < 0.05;
              return (
                <li
                  key={key}
                  className="flex flex-wrap items-center gap-x-2 gap-y-1 rounded-lg border border-outline-variant/40 px-3 py-2 text-sm"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="truncate text-on-surface">
                        {candidate.release_name ??
                          candidate.title ??
                          displayLanguage(candidate.language) ??
                          candidate.language ??
                          candidate.provider}
                      </span>
                      {perfect && (
                        <Badge variant="default">{strings.subtitles.perfectMatch}</Badge>
                      )}
                      {candidate.hearing_impaired && (
                        <Badge variant="muted">{strings.subtitles.sdH}</Badge>
                      )}
                      {candidate.forced && <Badge variant="muted">{strings.subtitles.forced}</Badge>}
                    </div>
                    <p className="mt-0.5 flex items-center gap-1.5 truncate text-xs text-on-surface-variant">
                      {candidate.language && (
                        <>
                          <span aria-hidden="true">{languageFlag(candidate.language)}</span>
                          <span>{displayLanguage(candidate.language) ?? candidate.language}</span>
                          {meta.length > 0 && <span aria-hidden="true">·</span>}
                        </>
                      )}
                      {meta}
                    </p>
                  </div>
                  <Button
                    variant="ghost"
                    onClick={() => {
                      setPreviewKey(key);
                      preview.mutate(candidate);
                    }}
                  >
                    {strings.subtitles.preview}
                  </Button>
                  <Button
                    variant="outline"
                    onClick={() => download.mutate(candidate)}
                    disabled={busy}
                  >
                    {busy ? strings.subtitles.downloading : strings.subtitles.download}
                  </Button>
                </li>
              );
            })}
          </ul>
        )}

        {previewKey && preview.isError && (
          <p role="alert" className="text-label-md text-error">
            {strings.subtitles.previewFailed}
          </p>
        )}
        {previewKey && preview.data && (
          <pre className="max-h-48 overflow-auto whitespace-pre-wrap rounded-lg bg-surface-container p-3 text-xs text-on-surface-variant">
            {preview.data}
          </pre>
        )}
        {download.isError && (
          <p role="alert" className="text-label-md text-error">
            {strings.subtitles.downloadFailed}
          </p>
        )}
      </div>
    </Dialog>
  );
}
