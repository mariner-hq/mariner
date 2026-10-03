import { useCallback, useEffect, useState } from "react";

import type { SettingsTab } from "@/features/player/hooks/use-player";

/**
 * Player chrome state: the settings/chat drawers, the next-up card,
 * autoplay-next and the idle auto-hide timer. Split out of the provider
 * (ADR-033) so the provider owns the playback lifecycle, not the overlay UI.
 *
 * Autoplay-next is profile-backed: the provider passes the preference value
 * and a write callback; without them the hook falls back to local state (the
 * pre-MAR-155 behaviour the unit test pins).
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

  /* Chrome auto-hide after 2.5s idle (design 07 main controls). */
  const poke = useCallback(() => setIdle(false), []);
  useEffect(() => {
    if (idle) return;
    const timeout = setTimeout(() => setIdle(true), 2_500);
    return () => clearTimeout(timeout);
  }, [idle]);

  /* Chrome toggles — stable no-arg wrappers so memoized children can pass
     them without recreating closures on every render. The drawers are
     mutually exclusive: one right-side drawer at a time (both push the stage
     with the same `right-80` rule). */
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
