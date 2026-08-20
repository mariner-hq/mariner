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

/** Record a resume hint for an item about to be opened in the player. */
export function setPlaybackLaunch(itemId: string, positionSeconds: number, durationSeconds: number): void {
  launches.set(itemId, { positionSeconds, durationSeconds });
}

/** Read + consume the hint (one-shot). */
export function takePlaybackLaunch(itemId: string): PlaybackLaunch | null {
  const hint = launches.get(itemId) ?? null;
  launches.delete(itemId);
  return hint;
}
