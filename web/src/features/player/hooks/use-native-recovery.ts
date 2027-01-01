import { useCallback, useEffect, useRef } from "react";
import type { RefObject } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { PlaybackMode } from "@/features/player/lib/direct-play";
import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { itemKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";

interface RecoveryParams {
  itemId: string;
  mode: PlaybackMode;
  enabled: boolean;
  startSeconds: number | null;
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
  itemId, mode, enabled, startSeconds, videoRef, autoPlayRef, playingRef,
  pendingSeekRef, positionRef, dispatch, switchToHls,
}: RecoveryParams) {
  const cache = useQueryClient();
  const deferred = useRef<number | null>(null);
  const attempt = useRef<symbol | null>(null);

  useEffect(() => () => {
    deferred.current = null;
    attempt.current = null;
  }, [itemId, mode, enabled, startSeconds]);

  const contentPosition = useCallback(() => {
    const time = pendingSeekRef.current ?? (videoRef.current?.currentTime || positionRef.current);
    return Math.max(0, time + (mode === "remux" ? startSeconds ?? 0 : 0));
  }, [mode, startSeconds, videoRef, pendingSeekRef, positionRef]);

  const recover = useCallback((position: number) => {
    if (attempt.current) return;
    const request = Symbol();
    attempt.current = request;
    dispatch({ type: "waiting" });
    // MediaError hides HTTP status. Check current access before allocating
    // an encoder; the HLS endpoint independently enforces the same grant.
    void cache.fetchQuery({
      queryKey: itemKeys.detail(itemId),
      staleTime: 0,
      retry: false,
      queryFn: async ({ signal }) => assertOk(await client.items.getById.get(itemId, { cache: "no-store", signal })),
    }).then(() => {
      if (attempt.current === request) switchToHls(position);
    }, () => {
      if (attempt.current === request) dispatch({ type: "error", message: strings.player.streamError });
    });
  }, [cache, dispatch, itemId, switchToHls]);

  const onNativeError = useCallback(() => {
    const video = videoRef.current;
    if (!enabled || !video?.error || video.error.code === 1 ||
        (mode !== "direct" && mode !== "remux") || startSeconds === null) return false;
    if (attempt.current || deferred.current !== null) return true;
    const position = contentPosition();
    if (!playingRef.current && !autoPlayRef.current && video.paused) {
      deferred.current = position;
      dispatch({ type: "ready" });
    } else {
      recover(position);
    }
    return true;
  }, [enabled, mode, startSeconds, videoRef, playingRef, autoPlayRef, contentPosition, recover, dispatch]);

  const resumeFailedSource = useCallback(() => {
    if (deferred.current === null) return false;
    const position = deferred.current;
    deferred.current = null;
    recover(position);
    return true;
  }, [recover]);

  const retryNativeSource = useCallback(() => {
    switchToHls(contentPosition());
  }, [switchToHls, contentPosition]);

  return { onNativeError, resumeFailedSource, retryNativeSource };
}
