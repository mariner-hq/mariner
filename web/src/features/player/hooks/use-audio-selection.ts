import { useCallback, useMemo, useState } from "react";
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

export function projectAudio(summary: NonNullable<Info["summary"]>, track: Track) {
  return { ...summary, audio_codec: track.codec, audio_channels: track.channels };
}

export function useAudioSelection(itemId: string, info: Info | undefined, solo: boolean) {
  const tracks = solo && info?.summary?.video_codec && info.audio_tracks.length > 1
    ? info.audio_tracks : undefined;
  const [launch, setLaunch] = useState<{ item: string; index: number | null | undefined } | null>(null);
  const [choice, setChoice] = useState<number>();
  const started = launch?.item === itemId;
  const preferred = started ? choice ?? launch.index : info?.preferred_audio_index;
  // An unmapped launch stays unmapped when the probe recovers. Only the
  // menu reflects refreshed metadata until an explicit switch.
  const selected = started && preferred === null ? undefined
    : tracks?.find((track) => track.track_index === preferred) ?? info?.audio_tracks[0];
  const audioIndex = tracks ? selected?.track_index : undefined;
  const audioTracks = useMemo(() => tracks?.map(option) ?? [], [tracks]);
  const summary = useMemo(() => {
    if (!info?.summary || !tracks || !selected) return info?.summary ?? null;
    return projectAudio(info.summary, selected);
  }, [info?.summary, tracks, selected]);
  // Null denotes probe fallback. An ordinary single-track source has no
  // explicit mapping but still supplies its language to subtitle selection.
  const startAudio = useCallback((index: number | null | undefined) => {
    setLaunch({ item: itemId, index });
    setChoice(undefined);
  }, [itemId]);
  const resetAudio = useCallback(() => setLaunch(null), []);
  return { tracks, selected, audioIndex, audioTracks, summary, startAudio, resetAudio, choose: setChoice };
}
