/** One-shot resume hint for opening the player from a continue-watching card.
 *
 * The home list already carries each row's saved position — handing it to the
 * player removes the dependency on a second `/playback-state` round-trip that
 * can disagree with the list (a row completed or re-written since the list was
 * fetched). The hint is consumed once by the player's resume decision, so a
 * stale hint can never leak into a later unrelated open of the same item.
 */

interface PlaybackLaunch {
  positionSeconds: number;
  durationSeconds: number;
}

const launches = new Map<string, PlaybackLaunch>();

/** Cap so an item that is never opened can't grow the map unboundedly — a
 *  hint is tiny, but the map is app-lifetime and the continue-watching list
 *  can churn many items. Evict the oldest entry when over. */
const MAX_LAUNCHES = 16;

/** Record a resume hint for an item about to be opened in the player. */
export function setPlaybackLaunch(itemId: string, positionSeconds: number, durationSeconds: number): void {
  if (launches.size >= MAX_LAUNCHES && !launches.has(itemId)) {
    const oldest = launches.keys().next().value;
    if (oldest !== undefined) launches.delete(oldest);
  }
  launches.set(itemId, { positionSeconds, durationSeconds });
}

/** Read + consume the hint (one-shot). */
export function takePlaybackLaunch(itemId: string): PlaybackLaunch | null {
  const hint = launches.get(itemId) ?? null;
  launches.delete(itemId);
  return hint;
}
