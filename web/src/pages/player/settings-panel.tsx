import { memo, useRef, useState } from "react";
import { Check, Info, X } from "lucide-react";
import { Tabs } from "@/components/ui/tabs";
import { useModalFocus } from "@/hooks/use-modal-focus";
import type { PlayerAudioTrack, PlayerQuality, PlayerSubtitleTrack, SettingsTab } from "@/hooks/use-player";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface SettingsPanelProps {
  open: boolean;
  onClose: () => void;
  /** The tab shown on open — the subtitles affordance opens here directly. */
  initialTab: SettingsTab;
  qualities: PlayerQuality[];
  activeQuality: string;
  onQualityChange: (id: string) => void;
  audioTracks: PlayerAudioTrack[];
  activeAudio: string;
  onAudioChange: (id: string) => void;
  subtitleTracks: PlayerSubtitleTrack[];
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

  const active = qualities.find((q) => q.id === activeQuality);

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
            {active?.transcoding && (
              <div className="mb-3 flex items-start gap-2 rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-sm text-on-surface-variant">
                <Info className="mt-0.5 h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />
                <span>{strings.player.transcodeReason}</span>
              </div>
            )}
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
          </section>
        )}

        {tab === "subtitles" && (
          <section aria-label={strings.player.subtitles}>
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
                        "flex w-full items-center justify-between rounded-lg px-3 py-2.5 text-left text-sm transition-colors",
                        selected ? "bg-secondary-container text-on-secondary-container" : "text-on-surface hover:bg-surface-container",
                      )}
                    >
                      <span>{track.label}</span>
                      {selected && <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />}
                    </button>
                  </li>
                );
              })}
            </ul>
          </section>
        )}
      </div>
    </div>
  );
});
