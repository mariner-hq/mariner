import type { OnFinishBehaviour } from "@/features/player/hooks/use-player-preferences";

export type FinishAction = "home" | "details" | "stay";

/** Resolve the post-play action for a finished title; party rooms are excluded because their shared transport owns the end. */
export function finishAction(
  behaviour: OnFinishBehaviour,
  { party, hasItem }: { party: boolean; hasItem: boolean },
): FinishAction {
  if (party) return "stay";
  if (behaviour === "home") return "home";
  if (behaviour === "details") return hasItem ? "details" : "stay";
  return "stay";
}
