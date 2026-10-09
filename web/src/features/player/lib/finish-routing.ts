import type { OnFinishBehaviour } from "@/features/player/hooks/use-player-preferences";

/** What to do when a title finishes with no next episode. */
export type FinishAction = "home" | "details" | "stay";

/** Resolve the post-play action for a finished title. Party rooms are
 *  excluded — their shared transport owns the end — and `details` needs a
 *  known item id. Pure so every branch is unit-testable without React. */
export function finishAction(
  behaviour: OnFinishBehaviour,
  { party, hasItem }: { party: boolean; hasItem: boolean },
): FinishAction {
  if (party) return "stay";
  if (behaviour === "home") return "home";
  if (behaviour === "details") return hasItem ? "details" : "stay";
  return "stay";
}
