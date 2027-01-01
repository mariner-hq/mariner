import { useCallback, useEffect, type RefObject } from "react";
import { useToast } from "@/components/ui/use-toast";
import { projectAudio, type useAudioSelection } from "@/features/player/hooks/use-audio-selection";
import { explainPlaybackMode, type PlaybackExplanation } from "@/features/player/lib/direct-play";
import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import type { LiveState } from "@/features/player/lib/player-utils";
import type { SourceTransition } from "@/features/player/lib/source-transition";
import { strings } from "@/lib/strings";

interface AudioSwitch {
  source: SourceTransition;
  audio: ReturnType<typeof useAudioSelection>;
  playback: PlaybackExplanation | null;
  disabled: boolean;
  failed: boolean;
  videoRef: RefObject<HTMLVideoElement | null>;
  playingRef: RefObject<boolean>;
  positionRef: RefObject<number>;
  liveRef: RefObject<LiveState>;
  endSessionRef: RefObject<() => void>;
  recoveriesRef: RefObject<number>;
  remuxFinalizedRef: RefObject<boolean>;
  setRemuxFinalized: (finalized: boolean) => void;
  setStartSeconds: (target: number) => void;
  setPlayback: (plan: PlaybackExplanation) => void;
  dispatch: MediaDispatch;
}

export function useAudioSwitch({
  source, audio: { tracks, audioIndex, summary, choose }, playback, disabled, failed,
  videoRef, playingRef, positionRef, liveRef, endSessionRef, recoveriesRef,
  remuxFinalizedRef, setRemuxFinalized, setStartSeconds, setPlayback, dispatch,
}: AudioSwitch) {
  const toast = useToast();
  useEffect(() => {
    if (failed && source.rollback()) toast.show(strings.player.audioSwitchFailed);
  }, [failed, source, toast]);

  const replace = useCallback((
    index: number | undefined, plan: PlaybackExplanation, target: number, play: boolean,
    restore?: (position: number, play: boolean) => void,
  ) => {
    endSessionRef.current();
    source.begin(plan.mode, target, play, restore);
    positionRef.current = 0;
    setRemuxFinalized(false);
    remuxFinalizedRef.current = false;
    recoveriesRef.current = 0;
    setStartSeconds(target);
    setPlayback(plan);
    choose(index);
    dispatch({ type: "dismissError" });
    dispatch({ type: "position", position: target });
  }, [source, endSessionRef, positionRef, setRemuxFinalized, remuxFinalizedRef, recoveriesRef,
    setStartSeconds, setPlayback, choose, dispatch]);

  return useCallback((id: string) => {
    const next = tracks?.find((track) => String(track.track_index) === id);
    if (!next || next.track_index === audioIndex || !playback || !summary || disabled) return;
    const nativeSeek = playback.mode === "hls" ? null : source.nativeSeek;
    const position = source.position ??
      (nativeSeek ?? videoRef.current?.currentTime ?? positionRef.current) + liveRef.current.startSeconds;
    const play = source.position !== null ? source.wantsPlay : playingRef.current;
    const plan = playback.mode === "hls" ? playback
      : explainPlaybackMode(videoRef.current, projectAudio(summary, next), true);
    replace(next.track_index, plan, position, play,
      (target, resume) => replace(audioIndex, playback, target, resume));
  }, [tracks, audioIndex, playback, summary, disabled, source, videoRef, positionRef, liveRef, playingRef, replace]);
}
