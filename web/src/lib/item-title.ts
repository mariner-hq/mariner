import { strings } from "@/lib/strings";

/** The minimal shape a display-title consumer needs — satisfied by
 *  `ItemResponse` and structurally similar card surfaces. */
export interface TitleSource {
  title: string | null;
  episode_number?: number | null;
}

/** The localized display title for a playable item.
 *
 *  Providers routinely omit episode names (TVDb `name` is null for many
 *  non-English series); the backend stores the empty title as the canonical
 *  "unnamed" marker. The UI owns the fallback so it follows the locale:
 *  unnamed episodes render `Episode {n}` from `episode_number`, everything
 *  else with no title stays `null`. */
export function itemDisplayTitle(item: TitleSource): string | null {
  if (item.title) return item.title;
  if (item.episode_number != null) return strings.show.episodeTitle(item.episode_number);
  return null;
}
