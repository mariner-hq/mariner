import { useCallback, useRef } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";
import { useLocation, useNavigate } from "@tanstack/react-router";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import type { PlaybackMode } from "@/features/player/lib/direct-play";

interface SessionParams {
  isMini: boolean;
  activeItemId: string;
  setIsMini: Dispatch<SetStateAction<boolean>>;
  setActiveItemId: Dispatch<SetStateAction<string>>;
  setSettingsOpen: Dispatch<SetStateAction<boolean>>;
  setResumeOpen: Dispatch<SetStateAction<boolean>>;
  setStartSeconds: Dispatch<SetStateAction<number | null>>;
  dispatch: MediaDispatch;
  persistNow: () => void;
  endSessionRef: RefObject<() => void>;
  autoPlayRef: RefObject<boolean>;
  pendingSeekRef: RefObject<number | null>;
  mode: PlaybackMode;
  fallbackToHls: () => void;
  refetchHls: () => Promise<unknown>;
}

/** Session lifecycle actions: open/close/leave, mini transitions, resume choice, error retry.
 *  Owns the router hooks and the mini-flag snapshot `leave` reads. */
export function usePlayerSession({
  isMini,
  activeItemId,
  setIsMini,
  setActiveItemId,
  setSettingsOpen,
  setResumeOpen,
  setStartSeconds,
  dispatch,
  persistNow,
  endSessionRef,
  autoPlayRef,
  pendingSeekRef,
  mode,
  fallbackToHls,
  refetchHls,
}: SessionParams) {
  const navigate = useNavigate();
  const location = useLocation();

  // Latest-value snapshot for `leave` — playback continues in the floating card once mini is active.
  const isMiniRef = useRef(false);
  isMiniRef.current = isMini;

  /* Resume dialog: nothing is playing yet, so nothing to park or rewind. Remux and HLS start
     their window at `startSeconds`, so media time 0 IS the resume point; direct play parks a
     position applied once metadata loads. */
  const resumeFromPosition = useCallback(
    (fromSeconds: number) => {
      setResumeOpen(false);
      autoPlayRef.current = true;
      endSessionRef.current();
      // `0` = start of the anchored window, `null` = no seek — only direct play parks a real position.
      pendingSeekRef.current = mode === "direct" ? (fromSeconds > 0 ? fromSeconds : null) : 0;
      setStartSeconds(Math.max(0, fromSeconds));
    },
    [setResumeOpen, autoPlayRef, endSessionRef, pendingSeekRef, setStartSeconds, mode],
  );

  /* Retry after a failure. HLS mints a fresh session (new id → new master URL → the attach
     effect re-runs). Direct/remux have no HLS session to refetch, so re-attaching the same src
     would just fail again — fall back to the transcode pipeline, which always works. */
  const dismissError = useCallback(() => {
    dispatch({ type: "dismissError" });
    if (mode === "direct" || mode === "remux") {
      autoPlayRef.current = true;
      fallbackToHls();
      return;
    }
    void refetchHls();
  }, [dispatch, mode, autoPlayRef, fallbackToHls, refetchHls]);

  const open = useCallback(
    (itemId: string) => {
      setIsMini(false);
      // Same item keeps the session; a different item resets via the activeItemId effect.
      // Clear the old anchor in the same batch as the id change — the HLS query
      // observes state before the reset effect, so a stale anchor would mint twice.
      if (activeItemId !== itemId) {
        if (activeItemId) persistNow();
        setStartSeconds(null);
      }
      setActiveItemId(itemId);
    },
    [activeItemId, persistNow, setIsMini, setActiveItemId, setStartSeconds],
  );

  const close = useCallback(() => {
    persistNow();
    endSessionRef.current();
    setIsMini(false);
    setSettingsOpen(false);
    setResumeOpen(false);
    setActiveItemId("");
  }, [persistNow, endSessionRef, setIsMini, setSettingsOpen, setResumeOpen, setActiveItemId]);

  const leave = useCallback(() => {
    if (isMiniRef.current) return; // playback continues in the floating card
    close();
  }, [close]);

  const enterMini = useCallback(() => {
    // Native PiP and fullscreen can't combine — leave fullscreen first.
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    setSettingsOpen(false);
    setIsMini(true);
    // The mini-player floats over the rest of the app — leave the player page
    // (PlayerPage's leave() sees the mini flag and keeps the session).
    if (location.pathname.startsWith("/player")) void navigate({ to: "/" });
  }, [location.pathname, navigate, setSettingsOpen, setIsMini]);

  const exitMini = useCallback(() => setIsMini(false), [setIsMini]);

  return { resumeFromPosition, dismissError, open, close, leave, enterMini, exitMini };
}
