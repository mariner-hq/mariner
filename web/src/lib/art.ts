import { ART_BASE_URL } from "@/lib/constants";

/** Art-URL helpers (design-system.md §7). Mock-scaffold URL builders — they
 *  will be replaced by real artwork endpoints at the API swap. */

/** Backdrop URL for detail heroes — deterministic per item seed. */
export function mockBackdrop(seed: string): string {
  return `${ART_BASE_URL}/${seed}/1280/720`;
}

/** Trickplay frames: one thumbnail per 30s of content (design-system.md §9). */
export const TRICKPLAY_INTERVAL_SECONDS = 30;

export function trickplayFrameUrl(seed: string, index: number): string {
  return `${ART_BASE_URL}/${seed}-trickplay-${index}/160/90`;
}
