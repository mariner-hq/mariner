import { memo, useState } from "react";
import { Check } from "lucide-react";
import { Tabs } from "@/components/ui/Tabs";
import type { SettingsTab } from "@/features/player/hooks/use-player";
import { PlayerDrawer } from "@/features/player/components/PlayerDrawer";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { SettingsQualitySection, type SettingsQualitySectionProps } from "@/features/player/components/SettingsQualitySection";
import { SettingsSubtitlesSection, type SettingsSubtitlesSectionProps } from "@/features/player/components/SettingsSubtitlesSection";
import { SettingsChaptersSection, type SettingsChaptersSectionProps } from "@/features/player/components/SettingsChaptersSection";
import type { AudioTrackOption } from "@/features/player/lib/settings-options";

export type { AudioTrackOption, SubtitleTrackOption } from "@/features/player/lib/settings-options";

export interface SettingsPanelProps {
  open: boolean;
  onClose: () => void;
  /** The tab shown on open — the subtitles affordance opens here directly. */
  initialTab: SettingsTab;
  quality: SettingsQualitySectionProps;
  audio: {
    audioTracks: AudioTrackOption[];
    activeAudio: string | null;
    onAudioChange: (id: string) => void;
  };
  subtitles: SettingsSubtitlesSectionProps;
  chapters: SettingsChaptersSectionProps;
}

export const SettingsPanel = memo(function SettingsPanel({ open, onClose, ...sections }: SettingsPanelProps) {
  return (
    <PlayerDrawer open={open} onClose={onClose} title={strings.player.settings}>
      <SettingsTabs key={sections.initialTab} {...sections} />
    </PlayerDrawer>
  );
});

function SettingsTabs({
  initialTab, quality, audio: { audioTracks, activeAudio, onAudioChange }, subtitles, chapters,
}: Omit<SettingsPanelProps, "open" | "onClose">) {
  const [tab, setTab] = useState(initialTab);
  return (
    <>
      <Tabs
        className="px-4"
        value={tab}
        tabs={[
          { id: "quality", label: strings.player.quality },
          ...(audioTracks.length > 0 ? [{ id: "audio" as const, label: strings.player.audio }] : []),
          { id: "subtitles", label: strings.player.subtitles },
          ...(chapters.chapters.length > 0 ? [{ id: "chapters" as const, label: strings.player.chapters }] : []),
        ]}
        onValueChange={setTab}
      />

      <div className="flex-1 space-y-6 overflow-y-auto p-4">
        {tab === "quality" && (
          <SettingsQualitySection {...quality} />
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
                        aria-pressed={selected}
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
          <SettingsSubtitlesSection {...subtitles} />
        )}

        {tab === "chapters" && (
          <SettingsChaptersSection {...chapters} />
        )}
      </div>
    </>
  );
}
