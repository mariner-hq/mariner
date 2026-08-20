import { useCallback, useEffect, useState } from "react";

import type { SettingsTab } from "@/features/player/hooks/use-player";

/**
 * Player chrome state: the settings drawer, the next-up card, autoplay-next
 * and the idle auto-hide timer. Split out of the provider (ADR-033) so the
 * provider owns the playback lifecycle, not the overlay UI.
 */
export function useChromeState() {
  const [idle, setIdle] = useState(true);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("quality");
  const [nextUpVisible, setNextUpVisible] = useState(false);
  const [autoplayNext, setAutoplayNext] = useState(true);

  /* Chrome auto-hide after 2.5s idle (design 07 main controls). */
  const poke = useCallback(() => setIdle(false), []);
  useEffect(() => {
    if (idle) return;
    const timeout = setTimeout(() => setIdle(true), 2_500);
    return () => clearTimeout(timeout);
  }, [idle]);

  /* Chrome toggles — stable no-arg wrappers so memoized children can pass
     them without recreating closures on every render. */
  const openSettings = useCallback(() => {
    setSettingsTab("quality");
    setSettingsOpen(true);
  }, []);
  const openSubtitles = useCallback(() => {
    setSettingsTab("subtitles");
    setSettingsOpen(true);
  }, []);
  const closeSettings = useCallback(() => setSettingsOpen(false), []);

  return {
    idle,
    settingsOpen,
    settingsTab,
    nextUpVisible,
    autoplayNext,
    setSettingsOpen,
    setSettingsTab,
    setNextUpVisible,
    setAutoplayNext,
    openSettings,
    openSubtitles,
    closeSettings,
    poke,
  };
}
