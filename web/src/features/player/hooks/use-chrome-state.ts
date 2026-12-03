import { useCallback, useEffect, useState } from "react";

import type { SettingsTab } from "@/features/player/hooks/use-player";

/**
 * Player overlay state: drawers, next-up, autoplay-next and the idle auto-hide
 * timer. Autoplay-next is profile-backed when the provider passes a value and
 * writer, otherwise local state.
 */
export interface ChromeStateOptions {
  autoplayNext?: boolean;
  onAutoplayNextChange?: (value: boolean) => void;
}

export function useChromeState(options: ChromeStateOptions = {}) {
  const [idle, setIdle] = useState(true);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("quality");
  const [chatOpen, setChatOpen] = useState(false);
  const [nextUpVisible, setNextUpVisible] = useState(false);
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

  /* Stable no-arg wrappers so memoized children can pass them without
     recreating closures. The drawers are mutually exclusive: one right-side
     drawer at a time (both push the stage with the same `right-80` rule). */
  const openSettings = useCallback(() => {
    setChatOpen(false);
    setSettingsTab("quality");
    setSettingsOpen(true);
  }, []);
  const openSubtitles = useCallback(() => {
    setChatOpen(false);
    setSettingsTab("subtitles");
    setSettingsOpen(true);
  }, []);
  const closeSettings = useCallback(() => setSettingsOpen(false), []);
  const openChat = useCallback(() => {
    setSettingsOpen(false);
    setChatOpen(true);
  }, []);
  const closeChat = useCallback(() => setChatOpen(false), []);

  return {
    idle,
    settingsOpen,
    settingsTab,
    chatOpen,
    nextUpVisible,
    autoplayNext,
    setSettingsOpen,
    setSettingsTab,
    setNextUpVisible,
    setAutoplayNext,
    openSettings,
    openSubtitles,
    closeSettings,
    openChat,
    closeChat,
    poke,
  };
}
