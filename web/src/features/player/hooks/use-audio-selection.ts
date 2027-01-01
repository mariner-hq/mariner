import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useToast } from "@/components/ui/use-toast";
import { displayLanguage, formatCodec } from "@/lib/format";
import { languageCode } from "@/lib/media-codes";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type Info = components["schemas"]["TechnicalInfoResponse"];
type Track = components["schemas"]["AudioTrackResponse"];

function option(track: Track) {
  const label = [
    displayLanguage(languageCode(track.language)),
    track.title,
    track.commentary && strings.player.commentary,
    track.visual_impaired && strings.player.audioDescription,
  ].filter(Boolean).join(" · ");
  const channels = [formatCodec(track.codec), track.channels, `#${track.track_index}`].filter(Boolean).join(" · ");
  return { id: String(track.track_index), label: label || `#${track.track_index}`, channels };
}

export function useAudioSelection(itemId: string, info: Info | undefined, solo: boolean, unmappedFallback: boolean) {
  const tracks = solo && info?.summary?.video_codec && info.audio_tracks.length > 1
    ? info.audio_tracks : undefined;
  const [choice, setChoice] = useState<{ item: string; index: number } | null>(null);
  // Late metadata can populate the menu, but assigning a track to an already
  // running fallback would replace its HLS reader at the original anchor.
  const currentChoice = choice?.item === itemId ? choice.index : undefined;
  const preferred = currentChoice ?? info?.preferred_audio_index;
  const selected = unmappedFallback && currentChoice === undefined
    ? undefined
    : tracks?.find((track) => track.track_index === preferred) ?? info?.audio_tracks[0];
  const audioIndex = tracks ? selected?.track_index : undefined;
  const audioTracks = useMemo(() => tracks?.map(option) ?? [], [tracks]);
  const summary = useMemo(() => {
    if (!info?.summary || !tracks || !selected) return info?.summary ?? null;
    return { ...info.summary, audio_codec: selected.codec, audio_channels: selected.channels };
  }, [info?.summary, tracks, selected]);
  // A preference refresh in the mini-player applies at the next launch.
  useEffect(() => {
    setChoice((current) => {
      if (audioIndex === undefined) return null;
      return current?.item === itemId && current.index === audioIndex
        ? current : { item: itemId, index: audioIndex };
    });
  }, [itemId, audioIndex]);
  const choose = useCallback((index: number | undefined) => {
    setChoice(index === undefined ? null : { item: itemId, index });
  }, [itemId]);
  return { tracks, selected, audioIndex, audioTracks, summary, choose };
}

/** One rollback per explicit change, retired when the replacement can play. */
export function useAudioRollback(
  itemId: string,
  failed: boolean,
) {
  const previous = useRef<(() => void) | null>(null);
  const toast = useToast();
  useEffect(() => () => { previous.current = null; }, [itemId]);
  useEffect(() => {
    if (!failed || !previous.current) return;
    const rollback = previous.current;
    previous.current = null;
    rollback();
    toast.show(strings.player.audioSwitchFailed);
  }, [failed, toast]);
  return previous;
}
