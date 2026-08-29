import { memo, useEffect, useRef, useState } from "react";
import { Check, X } from "lucide-react";
import { Tabs } from "@/components/ui/Tabs";
import { useModalFocus } from "@/hooks/use-modal-focus";
import type { QualityOption, SettingsTab, SubtitleStyle } from "@/features/player/hooks/use-player";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { SettingsQualitySection } from "@/features/player/components/SettingsQualitySection";
import { SettingsSubtitlesSection } from "@/features/player/components/SettingsSubtitlesSection";
import type { PlaybackMode } from "@/features/player/lib/direct-play";
import type { AudioTrackOption, SubtitleTrackOption } from "@/features/player/lib/settings-options";

export type { AudioTrackOption, SubtitleTrackOption } from "@/features/player/lib/settings-options";

export interface SettingsPanelProps {
  open: boolean;
  onClose: () => void;
  /** The tab shown on open — the subtitles affordance opens here directly. */
  initialTab: SettingsTab;
  /** Quality tiers from the parsed HLS renditions, Auto first. */
  qualities: QualityOption[];
  activeQuality: string;
  onQualityChange: (id: string) => void;
  /** False on direct and Safari-native HLS — the ladder renders disabled. */
  qualityControllable: boolean;
  /** How this item is playing — decided under the hood; the quality tab
   *  reads it to describe the experience honestly without exposing the
   *  direct/remux/HLS mechanics. */
  mode: PlaybackMode;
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

/** Player settings drawer — Quality / Audio / Subtitles tabs (07). */
export const SettingsPanel = memo(function SettingsPanel({
  open,
  onClose,
  initialTab,
  qualities,
  activeQuality,
  onQualityChange,
  qualityControllable,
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
          // No alternate audio tracks today (the HLS ladder muxes one shared
          // audio stream) — hide the tab instead of shipping a dead section.
          ...(audioTracks.length > 0 ? [{ id: "audio" as const, label: strings.player.audio }] : []),
          { id: "subtitles", label: strings.player.subtitles },
        ]}
        onValueChange={setTab}
      />

      <div className="flex-1 space-y-6 overflow-y-auto p-4">
        {tab === "quality" && (
          <SettingsQualitySection
            mode={mode}
            qualities={qualities}
            activeQuality={activeQuality}
            onQualityChange={onQualityChange}
            controllable={qualityControllable}
          />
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
          <SettingsSubtitlesSection
            subtitleTracks={subtitleTracks}
            activeSubtitle={activeSubtitle}
            onSubtitleChange={onSubtitleChange}
            subtitleOffset={subtitleOffset}
            onSubtitleOffsetChange={onSubtitleOffsetChange}
            subtitleStyle={subtitleStyle}
            onSubtitleStyleChange={onSubtitleStyleChange}
          />
        )}
      </div>
    </div>
  );
});
