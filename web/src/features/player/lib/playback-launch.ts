/**
 * One-shot resume hint when opening the player from continue-watching, avoiding a
 * second `/playback-state` fetch that can disagree with the list. Consumed on read,
 * so a stale hint never leaks into a later open of the same item.
 */

interface PlaybackLaunch {
  positionSeconds: number;
  durationSeconds: number;
}

const launches = new Map<string, PlaybackLaunch>();

/** Bounds the app-lifetime map; the oldest hint is evicted when full. */
const MAX_LAUNCHES = 16;

export function setPlaybackLaunch(itemId: string, positionSeconds: number, durationSeconds: number): void {
  if (launches.size >= MAX_LAUNCHES && !launches.has(itemId)) {
    const oldest = launches.keys().next().value;
    if (oldest !== undefined) launches.delete(oldest);
  }
  launches.set(itemId, { positionSeconds, durationSeconds });
}

export function takePlaybackLaunch(itemId: string): PlaybackLaunch | null {
  const hint = launches.get(itemId) ?? null;
  launches.delete(itemId);
  return hint;
}
