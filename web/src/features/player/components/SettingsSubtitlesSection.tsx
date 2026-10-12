import { Check } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { SubtitleStyle } from "@/features/player/hooks/use-player";
import type { SubtitleTrackOption } from "@/features/player/lib/settings-options";

export interface SettingsSubtitlesSectionProps {
  subtitleTracks: SubtitleTrackOption[];
  activeSubtitle: string | null;
  onSubtitleChange: (id: string | null) => void;
  /** Manual subtitle sync offset in seconds (positive = subtitles early). */
  subtitleOffset: number;
  onSubtitleOffsetChange: (seconds: number) => void;
  /** Subtitle appearance (settings → subtitles → style). */
  subtitleStyle: SubtitleStyle;
  onSubtitleStyleChange: (style: SubtitleStyle) => void;
}

/** A small segmented picker for the subtitle style options. */
function StyleGroup({
  label,
  options,
  value,
  onChange,
}: {
  label: string;
  options: { id: string; label: string }[];
  value: string;
  onChange: (id: string) => void;
}) {
  return (
    <div>
      <p className="mb-1 text-xs uppercase tracking-wider text-on-surface-variant">{label}</p>
      <div className="flex flex-wrap gap-1">
        {options.map((option) => (
          <button
            key={option.id}
            type="button"
            onClick={() => onChange(option.id)}
            className={cn(
              "rounded-lg px-2.5 py-1 text-xs transition-colors",
              value === option.id
                ? "bg-secondary-container text-on-secondary-container"
                : "text-on-surface hover:bg-surface-container",
            )}
          >
            {option.label}
          </button>
        ))}
      </div>
    </div>
  );
}

/** The subtitles tab: track selection (Off + tracks with forced badges), the
 *  manual sync offset, and the appearance style pickers. Sync + style only
 *  make sense when there is something to display, so they hide entirely for
 *  tracks-less items. */
export function SettingsSubtitlesSection({
  subtitleTracks,
  activeSubtitle,
  onSubtitleChange,
  subtitleOffset,
  onSubtitleOffsetChange,
  subtitleStyle,
  onSubtitleStyleChange,
}: SettingsSubtitlesSectionProps) {
  return (
    <section aria-label={strings.player.subtitles}>
      {subtitleTracks.length === 0 ? (
        <p className="text-sm text-on-surface-variant">{strings.player.noSubtitles}</p>
      ) : (
        <ul className="space-y-1">
          <li>
            <button
              type="button"
              onClick={() => onSubtitleChange(null)}
              className={cn(
                "flex w-full items-center justify-between rounded-lg px-3 py-2.5 text-left text-sm transition-colors",
                activeSubtitle === null ? "bg-secondary-container text-on-secondary-container" : "text-on-surface hover:bg-surface-container",
              )}
            >
              <span>{strings.player.off}</span>
              {activeSubtitle === null && <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />}
            </button>
          </li>
          {subtitleTracks.map((track) => {
            const selected = track.id === activeSubtitle;
            // Unservable bitmap tracks stay listed but inert with an honest
            // note; the raw ISO code is the secondary line for a servable track
            // whose label is a human-readable language name.
            const secondary = !track.servable
              ? strings.player.subtitleNotSupported
              : (track.detail ??
                (track.language && track.label !== track.language ? track.language : null));
            return (
              <li key={track.id}>
                <button
                  type="button"
                  onClick={() => onSubtitleChange(track.id)}
                  disabled={!track.servable}
                  className={cn(
                    "flex w-full items-center justify-between gap-2 rounded-lg px-3 py-2.5 text-left text-sm transition-colors",
                    selected ? "bg-secondary-container text-on-secondary-container" : "text-on-surface hover:bg-surface-container",
                    !track.servable && "cursor-not-allowed opacity-50 hover:bg-transparent",
                  )}
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <span className="flex min-w-0 flex-col">
                      <span className="flex min-w-0 items-center gap-2">
                        <span className="truncate">{track.label}</span>
                        {track.forced && (
                          <Badge variant="muted">{strings.player.forced}</Badge>
                        )}
                        {track.hearingImpaired && (
                          <Badge variant="muted">{strings.player.sdh}</Badge>
                        )}
                      </span>
                      {secondary && (
                        <span className="truncate text-xs text-on-surface-variant">{secondary}</span>
                      )}
                    </span>
                  </span>
                  {selected && <Check className="h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />}
                </button>
              </li>
            );
          })}
        </ul>
      )}

      {subtitleTracks.length > 0 && (
        <>
          {/* Manual sync offset for mis-timed sources. */}
          <div className="mt-4 flex items-center justify-between rounded-lg border border-outline-variant/40 bg-surface-container p-3">
            <div className="min-w-0">
              <p className="text-sm font-medium text-on-surface">{strings.player.subtitleSync}</p>
              <p className="truncate text-xs text-on-surface-variant">
                {strings.player.subtitleSyncHint(strings.player.subtitleOffsetLabel(subtitleOffset))}
              </p>
            </div>
            <div className="flex items-center gap-1">
              <button
                type="button"
                aria-label={strings.player.subtitleSyncLater}
                onClick={() => onSubtitleOffsetChange(subtitleOffset - 0.5)}
                className="rounded-lg px-2.5 py-1 text-sm text-on-surface transition-colors hover:bg-surface-variant/50"
              >
                −
              </button>
              <span className="w-12 text-center text-numeral-data text-on-surface-variant">
                {strings.player.subtitleOffsetLabel(subtitleOffset)}
              </span>
              <button
                type="button"
                aria-label={strings.player.subtitleSyncEarlier}
                onClick={() => onSubtitleOffsetChange(subtitleOffset + 0.5)}
                className="rounded-lg px-2.5 py-1 text-sm text-on-surface transition-colors hover:bg-surface-variant/50"
              >
                +
              </button>
              <button
                type="button"
                aria-label={strings.player.subtitleSyncReset}
                onClick={() => onSubtitleOffsetChange(0)}
                disabled={subtitleOffset === 0}
                className="ml-1 rounded-lg px-2 py-1 text-xs text-on-surface-variant transition-colors hover:bg-surface-variant/50 disabled:opacity-40"
              >
                {strings.player.subtitleSyncReset}
              </button>
            </div>
          </div>

          {/* Subtitle appearance — size / color / background / height. */}
          <div className="mt-3 space-y-3 rounded-lg border border-outline-variant/40 bg-surface-container p-3">
            <p className="text-sm font-medium text-on-surface">{strings.player.subtitleStyle}</p>
            <StyleGroup
              label={strings.player.subtitleSize}
              value={subtitleStyle.size}
              onChange={(id) => onSubtitleStyleChange({ ...subtitleStyle, size: id as SubtitleStyle["size"] })}
              options={[
                { id: "sm", label: strings.player.subtitleSizeSmall },
                { id: "md", label: strings.player.subtitleSizeMedium },
                { id: "lg", label: strings.player.subtitleSizeLarge },
              ]}
            />
            <StyleGroup
              label={strings.player.subtitleColor}
              value={subtitleStyle.color}
              onChange={(id) => onSubtitleStyleChange({ ...subtitleStyle, color: id as SubtitleStyle["color"] })}
              options={[
                { id: "white", label: strings.player.subtitleColorWhite },
                { id: "yellow", label: strings.player.subtitleColorYellow },
              ]}
            />
            <StyleGroup
              label={strings.player.subtitleBackground}
              value={subtitleStyle.background}
              onChange={(id) =>
                onSubtitleStyleChange({ ...subtitleStyle, background: id as SubtitleStyle["background"] })
              }
              options={[
                { id: "translucent", label: strings.player.subtitleBackgroundTranslucent },
                { id: "solid", label: strings.player.subtitleBackgroundSolid },
                { id: "none", label: strings.player.subtitleBackgroundNone },
              ]}
            />
            <StyleGroup
              label={strings.player.subtitlePosition}
              value={subtitleStyle.position}
              onChange={(id) =>
                onSubtitleStyleChange({ ...subtitleStyle, position: id as SubtitleStyle["position"] })
              }
              options={[
                { id: "low", label: strings.player.subtitlePositionLow },
                { id: "high", label: strings.player.subtitlePositionHigh },
              ]}
            />
          </div>
        </>
      )}
    </section>
  );
}
