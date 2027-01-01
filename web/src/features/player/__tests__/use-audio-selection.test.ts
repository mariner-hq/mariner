import { act, renderHook } from "@testing-library/react";
import { expect, it } from "vitest";
import { useAudioSelection } from "@/features/player/hooks/use-audio-selection";
import type { components } from "@/types/api";

const info: components["schemas"]["TechnicalInfoResponse"] = {
  audio_tracks: [1, 4].map(track_index => ({
    track_index, language: track_index === 1 ? "eng" : "fra",
    is_default: false, commentary: false, visual_impaired: false,
  })),
  preferred_audio_index: 4, subtitle_tracks: [], probe_state: "ok", probe_attempts: 0,
  hls_audio_selection: true, source_hdr: false, hdr_output_available: false, high_bit_depth: false,
  summary: { video_codec: "h264", created_at: 0, updated_at: 0 },
};

it("preserves the single track's subtitle language without requesting audio mapping", () => {
  const single = { ...info, audio_tracks: info.audio_tracks.slice(0, 1) };
  const { result } = renderHook(() => useAudioSelection("episode", single, true));
  act(() => result.current.startAudio(result.current.audioIndex));
  expect(result.current.selected?.language).toBe("eng");
  expect(result.current.audioIndex).toBeUndefined();
});

it("pins the launch default across a preference refresh and resets it at the next launch", () => {
  const { result, rerender } = renderHook((preferred: number) =>
    useAudioSelection("episode", { ...info, preferred_audio_index: preferred }, true), { initialProps: 4 });
  act(() => result.current.startAudio(result.current.audioIndex));
  rerender(1);
  expect(result.current.audioIndex).toBe(4);
  act(() => result.current.resetAudio());
  expect(result.current.audioIndex).toBe(1);
});
