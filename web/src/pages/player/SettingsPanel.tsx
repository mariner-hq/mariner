import { memo, useRef, useState } from "react";
import { Check, Info, X } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Tabs } from "@/components/ui/Tabs";
import { useModalFocus } from "@/hooks/use-modal-focus";
import type { QualityOption, SettingsTab } from "@/hooks/use-player";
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

export interface SettingsPanelProps {
  open: boolean;
  onClose: () => void;
  /** The tab shown on open — the subtitles affordance opens here directly. */
  initialTab: SettingsTab;
  /** Quality tiers from the parsed HLS renditions, Auto first. */
  qualities: QualityOption[];
  activeQuality: string;
  onQualityChange: (id: string) => void;
  audioTracks: AudioTrackOption[];
  activeAudio: string | null;
  onAudioChange: (id: string) => void;
  subtitleTracks: SubtitleTrackOption[];
  activeSubtitle: string | null;
  onSubtitleChange: (id: string | null) => void;
}

/** Player settings drawer — Quality / Audio / Subtitles tabs (07). */
export const SettingsPanel = memo(function SettingsPanel({
  open,
  onClose,
  initialTab,
  qualities,
  activeQuality,
  onQualityChange,
  audioTracks,
  activeAudio,
  onAudioChange,
  subtitleTracks,
  activeSubtitle,
  onSubtitleChange,
}: SettingsPanelProps) {
  // The drawer unmounts on close, so this always starts on the requested tab.
  const [tab, setTab] = useState<SettingsTab>(initialTab);
  const panelRef = useRef<HTMLDivElement>(null);
  useModalFocus(open, panelRef, onClose);

  if (!open) return null;

  return (
    <div
      ref={panelRef}
      role="dialog"
      aria-label={strings.player.settings}
      tabIndex={-1}
      className="fixed inset-y-0 right-0 z-40 flex w-80 max-w-full flex-col border-l border-outline-variant bg-surface-container-high shadow-2xl focus:outline-none"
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
            {/* HLS always transcodes (fixed rendition ladder) — the note is
                plain-language transparency, design 07 P7.6. */}
            <div className="mb-3 flex items-start gap-2 rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-sm text-on-surface-variant">
              <Info className="mt-0.5 h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />
              <span>{strings.player.transcodeReason}</span>
            </div>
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
          </section>
        )}
      </div>
    </div>
  );
});
