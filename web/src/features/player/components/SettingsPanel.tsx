import { memo, useEffect, useState } from "react";
import { Check } from "lucide-react";
import { Tabs } from "@/components/ui/Tabs";
import type { QualityOption, SettingsTab, SubtitleStyle } from "@/features/player/hooks/use-player";
import { PlayerDrawer } from "@/features/player/components/PlayerDrawer";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { SettingsQualitySection } from "@/features/player/components/SettingsQualitySection";
import { SettingsSubtitlesSection } from "@/features/player/components/SettingsSubtitlesSection";
import { SettingsChaptersSection } from "@/features/player/components/SettingsChaptersSection";
import type { PlaybackExplanation } from "@/features/player/lib/direct-play";
import type { Chapter } from "@/features/player/lib/chapters";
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
  hdrAvailable?: boolean;
  hdrEnabled?: boolean;
  hdrTransitioning?: boolean;
  hdrKind?: "hdr" | "tenbit";
  onHdrChange?: (enabled: boolean) => void;
  /** How this item is playing and why; the quality tab describes the
   *  experience without exposing direct/remux/HLS mechanics. `null` = undecided. */
  explanation: PlaybackExplanation | null;
  audioTracks: AudioTrackOption[];
  activeAudio: string | null;
  onAudioChange: (id: string) => void;
  subtitleTracks: SubtitleTrackOption[];
  activeSubtitle: string | null;
  onSubtitleChange: (id: string | null) => void;
  /** Manual subtitle sync offset in seconds (positive = subtitles early). */
  subtitleOffset: number;
  onSubtitleOffsetChange: (seconds: number) => void;
  subtitleStyle: SubtitleStyle;
  onSubtitleStyleChange: (style: SubtitleStyle) => void;
  /** Party-only shared burn-in track and explicit clear control. */
  sharedBurnTrackId?: string | null;
  onClearSharedBurn?: () => void;
  /** Embedded chapters — the Chapters tab renders only when non-empty. */
  chapters: Chapter[];
  onChapterSelect: (startSeconds: number) => void;
}

/** Player settings drawer — Quality / Audio / Subtitles tabs. */
export const SettingsPanel = memo(function SettingsPanel({
  open,
  onClose,
  initialTab,
  qualities,
  activeQuality,
  onQualityChange,
  qualityControllable,
  hdrAvailable = false,
  hdrEnabled = false,
  hdrTransitioning = false,
  hdrKind = "hdr",
  onHdrChange,
  explanation,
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
  sharedBurnTrackId,
  onClearSharedBurn,
  chapters,
  onChapterSelect,
}: SettingsPanelProps) {
  // The drawer renders `null` while closed but stays mounted, so local tab
  // state would otherwise survive close/reopen and the requested tab (e.g. the
  // CC button's subtitles tab) would never apply. Sync it.
  const [tab, setTab] = useState<SettingsTab>(initialTab);
  useEffect(() => setTab(initialTab), [initialTab]);

  return (
    <PlayerDrawer open={open} onClose={onClose} title={strings.player.settings}>
      <Tabs
        className="px-4"
        value={tab}
        tabs={[
          { id: "quality", label: strings.player.quality },
          // The HLS ladder muxes one shared audio stream — hide the tab when empty.
          ...(audioTracks.length > 0 ? [{ id: "audio" as const, label: strings.player.audio }] : []),
          { id: "subtitles", label: strings.player.subtitles },
          ...(chapters.length > 0 ? [{ id: "chapters" as const, label: strings.player.chapters }] : []),
        ]}
        onValueChange={setTab}
      />

      <div className="flex-1 space-y-6 overflow-y-auto p-4">
        {tab === "quality" && (
          <SettingsQualitySection
            explanation={explanation}
            qualities={qualities}
            activeQuality={activeQuality}
            onQualityChange={onQualityChange}
            controllable={qualityControllable}
            hdrAvailable={hdrAvailable}
            hdrEnabled={hdrEnabled}
            hdrTransitioning={hdrTransitioning}
            hdrKind={hdrKind}
            onHdrChange={onHdrChange}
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
            sharedBurnTrackId={sharedBurnTrackId}
            onClearSharedBurn={onClearSharedBurn}
          />
        )}

        {tab === "chapters" && (
          <SettingsChaptersSection chapters={chapters} onSelect={onChapterSelect} />
        )}
      </div>
    </PlayerDrawer>
  );
});
