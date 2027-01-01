import { useCallback, useEffect, useState } from "react";

import type { SettingsTab } from "@/features/player/hooks/use-player";

/**
 * Player overlay state: drawers, next-up, autoplay-next and the idle auto-hide
 * timer. Autoplay-next is profile-backed when the provider passes a value and
 * writer, otherwise local state.
 */
export interface ChromeStateOptions {
  blocked?: boolean;
  autoplayNext?: boolean;
  onAutoplayNextChange?: (value: boolean) => void;
}

export function useChromeState(options: ChromeStateOptions = {}) {
  const [idle, setIdle] = useState(true);
  const [drawer, setDrawer] = useState<"settings" | "episodes" | "chat" | null>(null);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("quality");
  const [nextUpVisible, showNextUp] = useState(false);
  const [autoplayNextLocal, setAutoplayNextLocal] = useState(true);

  const autoplayNext = options.autoplayNext ?? autoplayNextLocal;
  const onAutoplayNextChange = options.onAutoplayNextChange;
  const setAutoplayNext = useCallback(
    (value: boolean) => {
      setAutoplayNextLocal(value);
      onAutoplayNextChange?.(value);
    },
    [onAutoplayNextChange],
  );

  /* Chrome auto-hides after 2.5s idle. */
  const poke = useCallback(() => setIdle(false), []);
  useEffect(() => {
    if (idle) return;
    const timeout = setTimeout(() => setIdle(true), 2_500);
    return () => clearTimeout(timeout);
  }, [idle]);

  const closeDrawer = useCallback(() => setDrawer(null), []);
  const openSettings = useCallback(() => {
    setSettingsTab("quality");
    setDrawer("settings");
  }, []);
  const openSubtitles = useCallback(() => {
    setSettingsTab("subtitles");
    setDrawer("settings");
  }, []);
  const openChat = useCallback(() => setDrawer("chat"), []);
  const openEpisodes = useCallback(() => setDrawer("episodes"), []);
  const setNextUpVisible = useCallback((visible: boolean) => {
    if (visible) closeDrawer();
    showNextUp(visible);
  }, [closeDrawer]);

  const activeDrawer = nextUpVisible || options.blocked ? null : drawer;
  return {
    idle,
    activeDrawer,
    settingsOpen: activeDrawer === "settings",
    settingsTab,
    openEpisodes,
    nextUpVisible,
    autoplayNext,
    closeDrawer,
    setSettingsTab,
    setNextUpVisible,
    setAutoplayNext,
    openSettings,
    openSubtitles,
    closeSettings: closeDrawer,
    openChat,
    closeChat: closeDrawer,
    poke,
  };
}
