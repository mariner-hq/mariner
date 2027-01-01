import { useMemo, useState } from "react";
import { Trash2, X } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { isApiError } from "@/lib/api";
import { displayLanguage, languageFlag } from "@/lib/format";
import { languageCode } from "@/lib/media-codes";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import {
  useDeleteSubtitle,
  useDownloadSubtitle,
  usePreviewSubtitle,
  useSearchSubtitles,
  useSubtitleTracks,
  type SubtitleCandidate,
} from "../hooks/use-subtitles";

export interface SubtitlePickerDialogProps {
  itemId: string;
  itemTitle: string;
  /** Also decides the "perfect match" tag. */
  itemFps?: number | null;
  open: boolean;
  onClose: () => void;
}

function formatCount(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return String(n);
}

/** Tracks already on the item plus an on-demand provider search whose results
 *  can be previewed and downloaded. Downloads are user actions only. */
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
  const remove = useDeleteSubtitle(itemId);
  const [previewKey, setPreviewKey] = useState<string | null>(null);

  const candidates = useMemo(() => search.data ?? [], [search.data]);
  const [languageFilter, setLanguageFilter] = useState<string | null>(null);

  const languageOptions = useMemo(() => {
    const codes = new Set<string>();
    for (const candidate of candidates) {
      if (candidate.language) codes.add(languageCode(candidate.language));
    }
    return [...codes].sort();
  }, [candidates]);

  // fps distance, then language, then most-downloaded; the filter narrows first.
  const visibleCandidates = useMemo(() => {
    const fpsDistance = (candidate: SubtitleCandidate): number =>
      itemFps != null && candidate.fps != null
        ? Math.abs(candidate.fps - itemFps)
        : Number.POSITIVE_INFINITY;
    return candidates
      .filter((candidate) => languageFilter == null || languageCode(candidate.language) === languageFilter)
      .sort((a, b) => {
        const distance = fpsDistance(a) - fpsDistance(b);
        if (distance !== 0) return distance;
        const languageA = a.language ?? "";
        const languageB = b.language ?? "";
        if (languageA !== languageB) return languageA.localeCompare(languageB);
        return (b.downloads ?? -1) - (a.downloads ?? -1);
      });
  }, [candidates, languageFilter, itemFps]);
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
      description={itemFps != null ? `${itemTitle} · ${itemFps} ${strings.subtitles.fps}` : itemTitle}
      className="max-w-2xl"
    >
      <div className="max-h-[70vh] space-y-4 overflow-y-auto pe-1">
        <div className="flex items-center justify-between gap-3">
          <h3 className="text-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.subtitles.available}
          </h3>
          <Button variant="outline" onClick={() => search.mutate()} disabled={search.isPending}>
            {search.isPending ? strings.subtitles.searching : strings.subtitles.findOnline}
          </Button>
        </div>

        {/* The subtitle provider's integrator terms require this credit at the
            point where subtitles are searched and picked. */}
        <p className="text-xs text-on-surface-variant">
          {strings.about.opensubtitles.creditPrefix}{" "}
          <a
            href={strings.about.opensubtitles.link}
            target="_blank"
            rel="noreferrer noopener"
            className="text-accent-sea-glass transition-colors hover:text-on-surface"
          >
            {strings.about.opensubtitles.linkLabel}
          </a>
        </p>

        {tracks.data && tracks.data.length > 0 ? (
          <ul className="max-h-72 space-y-1 overflow-y-auto pe-1">
            {tracks.data.map((track) => (
              <li
                key={track.id}
                className="flex flex-wrap items-center gap-2 rounded-lg bg-surface-container px-3 py-2 text-sm text-on-surface"
              >
                {track.language ? (
                  <span className="flex items-center gap-1.5">
                    <span aria-hidden="true">{languageFlag(track.language)}</span>
                    <span className="truncate">
                      {displayLanguage(track.language) ?? track.language}
                    </span>
                  </span>
                ) : (
                  <span className="truncate">{track.title ?? strings.player.default}</span>
                )}
                {track.language && track.title && (
                  <span className="truncate text-xs text-on-surface-variant">{track.title}</span>
                )}
                <Badge variant="outline">{track.format}</Badge>
                {track.forced && <Badge variant="warning">{strings.subtitles.forced}</Badge>}
                {track.hearing_impaired && (
                  <Badge variant="accent">{strings.subtitles.sdH}</Badge>
                )}
                {!track.servable && (
                  <Badge variant="muted">{strings.subtitles.notSupported}</Badge>
                )}
                {track.source === "downloaded" && (
                  <button
                    type="button"
                    aria-label={strings.subtitles.removeTrack(
                      track.title ?? track.language ?? track.format,
                    )}
                    title={strings.subtitles.remove}
                    onClick={() => remove.mutate(track.id)}
                    disabled={remove.isPending}
                    className="ms-auto rounded-md p-1.5 text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-error disabled:opacity-50"
                  >
                    <Trash2 className="h-4 w-4" aria-hidden="true" />
                  </button>
                )}
              </li>
            ))}
          </ul>
        ) : (
          <p className="text-body-md text-on-surface-variant">{strings.subtitles.none}</p>
        )}

        {remove.isError && (
          <p role="alert" className="text-label-md text-error">
            {strings.subtitles.removeFailed}
          </p>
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

        {languageOptions.length > 1 && (
          <div className="flex flex-wrap items-center gap-1">
            <button
              type="button"
              aria-pressed={languageFilter === null}
              onClick={() => setLanguageFilter(null)}
              className={cn(
                "rounded-full px-2.5 py-0.5 text-xs font-medium transition-colors",
                languageFilter === null
                  ? "bg-secondary-container text-on-secondary-container"
                  : "bg-surface-container-high text-on-surface-variant hover:text-on-surface",
              )}
            >
              {strings.subtitles.allLanguages}
            </button>
            {languageOptions.map((code) => (
              <button
                key={code}
                type="button"
                aria-pressed={languageFilter === code}
                onClick={() => setLanguageFilter(code)}
                className={cn(
                  "flex items-center gap-1 rounded-full px-2.5 py-0.5 text-xs font-medium transition-colors",
                  languageFilter === code
                    ? "bg-secondary-container text-on-secondary-container"
                    : "bg-surface-container-high text-on-surface-variant hover:text-on-surface",
                )}
              >
                <span aria-hidden="true">{languageFlag(code)}</span>
                {displayLanguage(code) ?? code}
              </button>
            ))}
          </div>
        )}

        {candidates.length > 0 && visibleCandidates.length === 0 && (
          <p className="text-label-md text-on-surface-variant">
            {strings.subtitles.noLanguageResults}
          </p>
        )}

        {visibleCandidates.length > 0 && (
          <ul className="max-h-72 space-y-1 overflow-y-auto pe-1">
            {visibleCandidates.map((candidate) => {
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
                        <Badge variant="accent">{strings.subtitles.sdH}</Badge>
                      )}
                      {candidate.forced && (
                        <Badge variant="warning">{strings.subtitles.forced}</Badge>
                      )}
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

        {previewKey && preview.isPending && (
          <p className="text-label-md text-on-surface-variant">{strings.subtitles.previewing}</p>
        )}
        {previewKey && preview.isError && (
          <p role="alert" className="text-label-md text-error">
            {strings.subtitles.previewFailed}
          </p>
        )}
        {previewKey && !preview.isPending && preview.data !== undefined && (
          <div className="rounded-lg bg-surface-container">
            <div className="flex items-center justify-between border-b border-outline-variant/30 px-3 py-1.5">
              <span className="text-label-md uppercase tracking-wider text-on-surface-variant">
                {strings.subtitles.preview}
              </span>
              <button
                type="button"
                aria-label={strings.common.closeDialog}
                onClick={() => {
                  setPreviewKey(null);
                  preview.reset();
                }}
                className="rounded p-1 text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-on-surface"
              >
                <X className="h-4 w-4" aria-hidden="true" />
              </button>
            </div>
            <pre className="max-h-48 overflow-auto whitespace-pre-wrap p-3 text-xs text-on-surface-variant">
              {preview.data}
            </pre>
          </div>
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
