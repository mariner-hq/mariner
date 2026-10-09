import { useCallback, useRef } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";
import { useLocation, useNavigate } from "@tanstack/react-router";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import type { PlaybackMode } from "@/features/player/lib/direct-play";

interface SessionParams {
  isMini: boolean;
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
  /** The decided playback mode — read by `dismissError` to pick the retry path. */
  mode: PlaybackMode;
  /** Retry fallback for a failed direct/remux attempt: switch to HLS. */
  fallbackToHls: () => void;
  refetchHls: () => Promise<unknown>;
}

/**
 * Session lifecycle actions — open/close/leave, the mini-player transitions,
 * the resume choice, and error retry. Owns the router hooks (the mini-player
 * navigates away from the player page) and the mini-flag snapshot for
 * `leave`.
 */
export function usePlayerSession({
  isMini,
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

  // Latest-value snapshot for `leave` — playback continues in the floating
  // card once the mini-player is active.
  const isMiniRef = useRef(false);
  isMiniRef.current = isMini;

  /* Resume dialog: the choice decides where playback starts. Nothing is
     playing yet — nothing to park or rewind. Direct play parks the content
     position to apply once metadata loads; remux (WI-5 v2) and HLS start
     their window at `startSeconds`, so media time 0 IS the resume point. */
  const resumeFromPosition = useCallback(
    (fromSeconds: number) => {
      setResumeOpen(false);
      autoPlayRef.current = true;
      endSessionRef.current();
      // `0` = start of the anchored window (remux; HLS also receives it and
      // ignores it), `null` = no seek — only direct play parks a real position.
      pendingSeekRef.current = mode === "direct" ? (fromSeconds > 0 ? fromSeconds : null) : 0;
      setStartSeconds(Math.max(0, fromSeconds));
    },
    [setResumeOpen, autoPlayRef, endSessionRef, pendingSeekRef, setStartSeconds, mode],
  );

  /* Retry after a failure. The retry path depends on the playback mode:
     - HLS: mint a fresh session (new session id → new master URL → the
       attach effect re-runs).
     - Direct / remux: `refetchHls` is a no-op (no HLS session exists — the
       query is disabled in those modes), so re-attaching the same src would
       just fail again. Fall back to the transcode pipeline — the same
       fallback the mode decision uses when probing fails — which always
       works. */
  const dismissError = useCallback(() => {
    dispatch({ type: "dismissError" });
    if (mode === "direct" || mode === "remux") {
      fallbackToHls();
      return;
    }
    void refetchHls();
  }, [dispatch, mode, fallbackToHls, refetchHls]);

  const open = useCallback(
    (itemId: string) => {
      setIsMini(false);
      // Restoring the mini-player for the same item keeps the session; a
      // different item resets via the activeItemId effect.
      setActiveItemId((prev) => (prev === itemId ? prev : itemId));
    },
    [setIsMini, setActiveItemId],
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
    // The mini-player floats over the rest of the app — leave the player
    // page (PlayerPage's leave() sees the mini flag and keeps the session).
    if (location.pathname.startsWith("/player")) void navigate({ to: "/" });
  }, [location.pathname, navigate, setSettingsOpen, setIsMini]);

  const exitMini = useCallback(() => setIsMini(false), [setIsMini]);

  return { resumeFromPosition, dismissError, open, close, leave, enterMini, exitMini };
}
