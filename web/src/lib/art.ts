import { ART_BASE_URL } from "@/lib/constants";

/** Mock-scaffold art-URL builders; real artwork endpoints arrive at the API swap. */

export function mockBackdrop(seed: string): string {
  return `${ART_BASE_URL}/${seed}/1280/720`;
}

export const TRICKPLAY_INTERVAL_SECONDS = 30;

export function trickplayFrameUrl(seed: string, index: number): string {
  return `${ART_BASE_URL}/${seed}-trickplay-${index}/160/90`;
}
