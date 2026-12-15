import { createContext, useContext } from "react";
import type { components } from "@/types/api";

export const MusicPlaybackContext = createContext<{
  play: (trackIds: readonly string[], index: number, resume?: boolean) => void;
  activeId: string | null;
  activeTrack?: components["schemas"]["ItemResponse"] | null;
  playing: boolean;
  toggle: () => void;
} | null>(null);

export function useMusicPlayback() {
  return useContext(MusicPlaybackContext);
}
