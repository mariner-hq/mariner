import { useState } from "react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { displayLanguage } from "@/lib/format";
import { strings } from "@/lib/strings";
import {
  useDownloadSubtitle,
  usePreviewSubtitle,
  useSearchSubtitles,
  useSubtitleTracks,
} from "../hooks/use-subtitles";

function trackLabel(language: string | null | undefined, title: string | null | undefined): string {
  return title ?? displayLanguage(language) ?? language ?? strings.player.default;
}

/**
 * Item-detail subtitle manager: the tracks already available for an item, plus
 * an on-demand provider search whose results can be previewed and downloaded.
 * Downloading is a user action only (never automatic). No playback controls
 * live here — the player consumes the resulting tracks.
 */
export function SubtitleManager({ itemId }: { itemId: string }) {
  const tracks = useSubtitleTracks(itemId);
  const search = useSearchSubtitles(itemId);
  const download = useDownloadSubtitle(itemId);
  const preview = usePreviewSubtitle(itemId);
  const [previewKey, setPreviewKey] = useState<string | null>(null);

  const candidates = search.data ?? [];

  return (
    <section aria-label={strings.subtitles.heading}>
      <div className="flex items-center justify-between gap-3">
        <h2 className="text-headline-md font-headline-md text-on-surface">
          {strings.subtitles.heading}
        </h2>
        <Button variant="outline" onClick={() => search.mutate()} disabled={search.isPending}>
          {search.isPending ? strings.subtitles.searching : strings.subtitles.findOnline}
        </Button>
      </div>

      {tracks.data && tracks.data.length > 0 ? (
        <ul className="mt-4 space-y-1">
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
        <p className="mt-3 text-sm text-on-surface-variant">{strings.subtitles.none}</p>
      )}

      {search.isError && (
        <p className="mt-3 text-sm text-on-surface-variant">{strings.subtitles.searchFailed}</p>
      )}

      {candidates.length > 0 && (
        <ul className="mt-4 space-y-1">
          {candidates.map((candidate) => {
            const key = `${candidate.provider}:${candidate.provider_file_id}`;
            const busy =
              download.isPending &&
              download.variables.provider_file_id === candidate.provider_file_id;
            return (
              <li
                key={key}
                className="flex flex-wrap items-center gap-2 rounded-lg border border-outline-variant/40 px-3 py-2 text-sm"
              >
                <span className="min-w-0 flex-1 truncate text-on-surface">
                  {candidate.release_name ??
                    candidate.title ??
                    displayLanguage(candidate.language) ??
                    candidate.language ??
                    candidate.provider}
                </span>
                {candidate.language && <Badge variant="muted">{candidate.language}</Badge>}
                {candidate.forced && <Badge variant="muted">{strings.subtitles.forced}</Badge>}
                {candidate.hearing_impaired && (
                  <Badge variant="muted">{strings.subtitles.sdH}</Badge>
                )}
                <Button
                  variant="ghost"
                  onClick={() => {
                    setPreviewKey(key);
                    preview.mutate(candidate);
                  }}
                >
                  {strings.subtitles.preview}
                </Button>
                <Button variant="outline" onClick={() => download.mutate(candidate)} disabled={busy}>
                  {busy ? strings.subtitles.downloading : strings.subtitles.download}
                </Button>
              </li>
            );
          })}
        </ul>
      )}

      {previewKey && preview.isError && (
        <p className="mt-3 text-sm text-on-surface-variant">{strings.subtitles.previewFailed}</p>
      )}
      {previewKey && preview.data && (
        <pre className="mt-3 max-h-64 overflow-auto whitespace-pre-wrap rounded-lg bg-surface-container p-3 text-xs text-on-surface-variant">
          {preview.data}
        </pre>
      )}
      {download.isError && (
        <p className="mt-3 text-sm text-on-surface-variant">{strings.subtitles.downloadFailed}</p>
      )}
    </section>
  );
}
