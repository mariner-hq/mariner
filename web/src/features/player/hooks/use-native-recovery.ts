import { useCallback, useLayoutEffect, useRef } from "react";
import type { RefObject } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { PlaybackMode } from "@/features/player/lib/direct-play";
import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { playerKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";

interface NativeFailure {
  phase: "paused" | "checking" | "failed";
}

interface RecoveryParams {
  recoveryTarget: RefObject<number | null>;
  itemId: string;
  mode: PlaybackMode;
  enabled: boolean;
  startSeconds: number | null;
  remuxFinalizeTick: number;
  videoRef: RefObject<HTMLVideoElement | null>;
  autoPlayRef: RefObject<boolean>;
  playingRef: RefObject<boolean>;
  pendingSeekRef: RefObject<number | null>;
  positionRef: RefObject<number>;
  dispatch: MediaDispatch;
  switchToHls: (position: number) => void;
}

/** A native element can't restart a terminated chunked response with a Range
 * request. Preserve its content clock across a single switch to solo HLS. */
export function useNativeRecovery({
  recoveryTarget,
  itemId, mode, enabled, startSeconds, remuxFinalizeTick, videoRef, autoPlayRef, playingRef,
  pendingSeekRef, positionRef, dispatch, switchToHls,
}: RecoveryParams) {
  const cache = useQueryClient();
  // Identity belongs to one failed attachment. Seeks update its target;
  // replacing the attachment or pausing retires the pending request.
  const failure = useRef<NativeFailure | null>(null);
  const retire = useCallback(() => {
    const previous = failure.current;
    failure.current = null;
    if (previous?.phase === "checking") {
      void cache.cancelQueries({ queryKey: playerKeys.recoveryAccess(itemId), exact: true });
    }
  }, [cache, itemId]);

  useLayoutEffect(() => retire, [retire, mode, enabled, startSeconds, remuxFinalizeTick]);

  const contentPosition = useCallback(() => {
    if (recoveryTarget.current !== null) return recoveryTarget.current;
    const time = pendingSeekRef.current ?? videoRef.current?.currentTime ?? positionRef.current;
    return Math.max(0, time + (mode === "remux" ? startSeconds ?? 0 : 0));
  }, [mode, startSeconds, videoRef, pendingSeekRef, positionRef, recoveryTarget]);

  const recover = useCallback((position: number) => {
    if (failure.current?.phase === "checking") return;
    recoveryTarget.current = position;
    const request: NativeFailure = { phase: "checking" };
    failure.current = request;
    dispatch({ type: "waiting" });
    // MediaError hides HTTP status. Check current access before allocating
    // an encoder; the HLS endpoint independently enforces the same grant.
    void cache.fetchQuery({
      queryKey: playerKeys.recoveryAccess(itemId),
      gcTime: 0,
      staleTime: 0,
      retry: false,
      queryFn: async ({ signal }) => {
        assertOk(await client.items.getById.get(itemId, { cache: "no-store", signal }));
        return true;
      },
    }).then(() => {
      if (failure.current === request) switchToHls(contentPosition());
    }, () => {
      if (failure.current !== request) return;
      failure.current = { phase: "failed" };
      dispatch({ type: "error", message: strings.player.streamError });
    });
  }, [cache, dispatch, itemId, switchToHls, contentPosition, recoveryTarget]);

  const onNativeError = useCallback(() => {
    const video = videoRef.current;
    if (!enabled || !video?.error || video.error.code === 1 ||
        (mode !== "direct" && mode !== "remux") || startSeconds === null) return false;
    if (failure.current) return true;
    const position = contentPosition();
    if (!playingRef.current && !autoPlayRef.current && video.paused) {
      recoveryTarget.current = position;
      failure.current = { phase: "paused" };
      dispatch({ type: "ready" });
    } else {
      recover(position);
    }
    return true;
  }, [enabled, mode, startSeconds, videoRef, playingRef, autoPlayRef, contentPosition, recover, dispatch, recoveryTarget]);

  const toggleFailedSource = useCallback(() => {
    const current = failure.current;
    if (!current) return false;
    if (current.phase === "checking") {
      retire();
      failure.current = { phase: "paused" };
      autoPlayRef.current = false;
      videoRef.current?.pause();
      dispatch({ type: "pause" });
      dispatch({ type: "ready" });
    } else if (current.phase === "paused") {
      recover(contentPosition());
    }
    return true;
  }, [retire, autoPlayRef, videoRef, dispatch, recover, contentPosition]);

  const finalizeFailedSource = useCallback(() => {
    const current = failure.current;
    if (!current) return null;
    retire();
    if (current.phase === "failed") dispatch({ type: "dismissError" });
    return { position: contentPosition(), play: current.phase === "checking" };
  }, [dispatch, retire, contentPosition]);
  const seekFailedSource = useCallback((target: number) => {
    if (!failure.current) return false;
    recoveryTarget.current = target;
    dispatch({ type: "position", position: target });
    return true;
  }, [dispatch, recoveryTarget]);

  const retryNativeSource = useCallback(() => {
    if (failure.current) recover(contentPosition());
    else switchToHls(contentPosition());
  }, [recover, switchToHls, contentPosition]);

  return { onNativeError, toggleFailedSource, retryNativeSource, seekFailedSource, finalizeFailedSource };
}
