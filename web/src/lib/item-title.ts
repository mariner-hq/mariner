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

/** The minimal shape the up-next context line needs — only the home feed's
 *  up-next payload sets these fields. */
export interface EpisodeContextSource {
  show_title?: string | null;
  season_number?: number | null;
  episode_number?: number | null;
}

/** The show context line for a recommended episode (`Show · S2E5`), or null
 *  unless the payload carries all three parts. One helper so two rails cannot
 *  label the same episode differently. */
export function episodeContextLabel(item: EpisodeContextSource): string | null {
  if (
    !item.show_title ||
    item.season_number == null ||
    item.episode_number == null
  ) {
    return null;
  }
  return strings.home.upNextContext(
    item.show_title,
    strings.detail.episodeNumber(item.season_number, item.episode_number),
  );
}
