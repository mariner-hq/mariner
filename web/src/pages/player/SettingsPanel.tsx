import { memo, useEffect, useRef, useState } from "react";
import { Check, Info, X } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Tabs } from "@/components/ui/Tabs";
import { useModalFocus } from "@/hooks/use-modal-focus";
import type { QualityOption, SettingsTab, SubtitleStyle } from "@/hooks/use-player";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/** A selectable subtitle track — mapped from the API track list by the page. */
export interface SubtitleTrackOption {
  id: string;
  label: string;
  language: string;
  forced: boolean;
}

/** A selectable audio track. The HLS ladder muxes a single shared audio
 *  stream into every rendition, so the list is empty today; the tab stays
 *  for the day the master playlist carries audio renditions. */
export interface AudioTrackOption {
  id: string;
  label: string;
  channels: string;
}

/** "+0.5s" / "−1.0s" / "0.0s" — the manual subtitle sync readout. */
function offsetLabel(seconds: number): string {
  if (seconds === 0) return "0.0s";
  const abs = `${Math.abs(seconds).toFixed(1)}s`;
  return seconds > 0 ? `+${abs}` : `−${abs}`;
}

export interface SettingsPanelProps {
  open: boolean;
  onClose: () => void;
  /** The tab shown on open — the subtitles affordance opens here directly. */
  initialTab: SettingsTab;
  /** Quality tiers from the parsed HLS renditions, Auto first. */
  qualities: QualityOption[];
  activeQuality: string;
  onQualityChange: (id: string) => void;
  /** How this item is playing — decided under the hood; the quality tab
   *  reads it to describe the experience honestly without exposing the
   *  direct/HLS mechanics. */
  mode: "direct" | "hls" | null;
  audioTracks: AudioTrackOption[];
  activeAudio: string | null;
  onAudioChange: (id: string) => void;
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

/** Player settings drawer — Quality / Audio / Subtitles tabs (07). */
export const SettingsPanel = memo(function SettingsPanel({
  open,
  onClose,
  initialTab,
  qualities,
  activeQuality,
  onQualityChange,
  mode,
  audioTracks,
  activeAudio,
  onAudioChange,
  subtitleTracks,
  activeSubtitle,
  onSubtitleChange,
  subtitleOffset,
  onSubtitleOffsetChange,
  subtitleStyle,
  onSubtitleStyleChange,
}: SettingsPanelProps) {
  // The drawer renders `null` while closed but stays mounted, so local tab
  // state would otherwise survive close/reopen and the requested tab
  // (e.g. the CC button's subtitles tab) would never apply. Sync it.
  const [tab, setTab] = useState<SettingsTab>(initialTab);
  useEffect(() => setTab(initialTab), [initialTab]);
  const panelRef = useRef<HTMLDivElement>(null);
  useModalFocus(open, panelRef, onClose);

  if (!open) return null;

  return (
    <div
      ref={panelRef}
      role="dialog"
      aria-label={strings.player.settings}
      tabIndex={-1}
      className="pointer-events-auto fixed inset-y-0 right-0 z-40 flex w-80 max-w-full flex-col border-l border-outline-variant bg-surface-container-high shadow-2xl focus:outline-none"
    >
      <div className="flex items-center justify-between border-b border-outline-variant/40 px-4 py-3">
        <h2 className="text-headline-md font-headline-md text-on-surface">{strings.player.settings}</h2>
        <button
          type="button"
          aria-label={strings.player.close}
          onClick={onClose}
          className="rounded-full p-1.5 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
        >
          <X className="h-5 w-5" />
        </button>
      </div>

      <Tabs
        className="px-4"
        value={tab}
        tabs={[
          { id: "quality", label: strings.player.quality },
          { id: "audio", label: strings.player.audio },
          { id: "subtitles", label: strings.player.subtitles },
        ]}
        onValueChange={setTab}
      />

      <div className="flex-1 space-y-6 overflow-y-auto p-4">
        {tab === "quality" && (
          <section aria-label={strings.player.quality}>
            {/* Direct play needs no ladder — the note is plain-language
                transparency, never a choice (design 07 P7.6). HLS always
                transcodes with the fixed rendition ladder. */}
            <div className="mb-3 flex items-start gap-2 rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-sm text-on-surface-variant">
              <Info className="mt-0.5 h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />
              <span>{mode === "direct" ? strings.player.directPlayNote : strings.player.transcodeReason}</span>
            </div>
            {mode !== "direct" && (
              <ul className="space-y-1">
                {qualities.map((quality) => {
                  const selected = quality.id === activeQuality;
                  return (
                    <li key={quality.id}>
                      <button
                        type="button"
                        onClick={() => onQualityChange(quality.id)}
                        className={cn(
                          "flex w-full items-center justify-between rounded-lg px-3 py-2.5 text-left transition-colors",
                          selected ? "bg-secondary-container text-on-secondary-container" : "text-on-surface hover:bg-surface-container",
                        )}
                      >
                        <span>
                          <span className="block text-sm font-medium">{quality.label}</span>
                          <span className="block text-xs text-on-surface-variant">
                            {quality.description ?? quality.bitrate}
                          </span>
                        </span>
                        {selected && <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />}
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </section>
        )}

        {tab === "audio" && (
          <section aria-label={strings.player.audio}>
            {audioTracks.length === 0 ? (
              <p className="text-sm text-on-surface-variant">{strings.player.noAudioTracks}</p>
            ) : (
              <ul className="space-y-1">
                {audioTracks.map((track) => {
                  const selected = track.id === activeAudio;
                  return (
                    <li key={track.id}>
                      <button
                        type="button"
                        onClick={() => onAudioChange(track.id)}
                        className={cn(
                          "flex w-full items-center justify-between rounded-lg px-3 py-2.5 text-left transition-colors",
                          selected ? "bg-secondary-container text-on-secondary-container" : "text-on-surface hover:bg-surface-container",
                        )}
                      >
                        <span>
                          <span className="block text-sm font-medium">{track.label}</span>
                          <span className="block text-xs text-on-surface-variant">{track.channels}</span>
                        </span>
                        {selected && <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />}
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </section>
        )}

        {tab === "subtitles" && (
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
                  return (
                    <li key={track.id}>
                      <button
                        type="button"
                        onClick={() => onSubtitleChange(track.id)}
                        className={cn(
                          "flex w-full items-center justify-between gap-2 rounded-lg px-3 py-2.5 text-left text-sm transition-colors",
                          selected ? "bg-secondary-container text-on-secondary-container" : "text-on-surface hover:bg-surface-container",
                        )}
                      >
                        <span className="flex min-w-0 items-center gap-2">
                          <span className="truncate">{track.label}</span>
                          {track.forced && (
                            <Badge variant="muted">{strings.player.forced}</Badge>
                          )}
                        </span>
                        {selected && <Check className="h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />}
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}

            {/* Sync + style only make sense when there is something to
                display — hide them entirely for tracks-less items. */}
            {subtitleTracks.length > 0 && (
              <>
                {/* Manual sync offset for mis-timed sources. */}
                <div className="mt-4 flex items-center justify-between rounded-lg border border-outline-variant/40 bg-surface-container p-3">
                  <div className="min-w-0">
                    <p className="text-sm font-medium text-on-surface">{strings.player.subtitleSync}</p>
                    <p className="truncate text-xs text-on-surface-variant">
                      {strings.player.subtitleSyncHint(offsetLabel(subtitleOffset))}
                    </p>
                  </div>
                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      aria-label={strings.player.subtitleSyncBack}
                      onClick={() => onSubtitleOffsetChange(subtitleOffset - 0.5)}
                      className="rounded-lg px-2.5 py-1 text-sm text-on-surface transition-colors hover:bg-surface-variant/50"
                    >
                      −
                    </button>
                    <span className="w-12 text-center text-numeral-data text-on-surface-variant">
                      {offsetLabel(subtitleOffset)}
                    </span>
                    <button
                      type="button"
                      aria-label={strings.player.subtitleSyncForward}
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
        )}
      </div>
    </div>
  );
});
