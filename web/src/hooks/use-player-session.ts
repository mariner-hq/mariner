import { useCallback, useRef } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";
import { useLocation, useNavigate } from "@tanstack/react-router";

interface SessionParams {
  isMini: boolean;
  setIsMini: Dispatch<SetStateAction<boolean>>;
  setActiveItemId: Dispatch<SetStateAction<string>>;
  setSettingsOpen: Dispatch<SetStateAction<boolean>>;
  setResumeOpen: Dispatch<SetStateAction<boolean>>;
  setStartSeconds: Dispatch<SetStateAction<number | null>>;
  setVideoError: Dispatch<SetStateAction<string | null>>;
  setBuffering: Dispatch<SetStateAction<boolean>>;
  persistNow: () => void;
  endSessionRef: RefObject<() => void>;
  autoPlayRef: RefObject<boolean>;
  pendingSeekRef: RefObject<number | null>;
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
  setVideoError,
  setBuffering,
  persistNow,
  endSessionRef,
  autoPlayRef,
  pendingSeekRef,
  refetchHls,
}: SessionParams) {
  const navigate = useNavigate();
  const location = useLocation();

  // Latest-value snapshot for `leave` — playback continues in the floating
  // card once the mini-player is active.
  const isMiniRef = useRef(false);
  isMiniRef.current = isMini;

  /* Resume dialog: the choice decides where playback starts. Nothing is
     playing yet — nothing to park or rewind. Direct play parks the position
     to apply once metadata loads. */
  const resumeFromPosition = useCallback(
    (fromSeconds: number) => {
      setResumeOpen(false);
      autoPlayRef.current = true;
      endSessionRef.current();
      pendingSeekRef.current = fromSeconds > 0 ? fromSeconds : null;
      setStartSeconds(Math.max(0, fromSeconds));
    },
    [setResumeOpen, autoPlayRef, endSessionRef, pendingSeekRef, setStartSeconds],
  );

  /* Retry after a failure: mint a fresh HLS session (new session id → new
     master URL → the attach effect re-runs) and clear the error. */
  const dismissError = useCallback(() => {
    setVideoError(null);
    setBuffering(true);
    void refetchHls();
  }, [refetchHls, setVideoError, setBuffering]);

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
