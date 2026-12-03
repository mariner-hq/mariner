import { strings } from "@/lib/strings";

/** Satisfied by `ItemResponse` and structurally similar card surfaces. */
export interface TitleSource {
  title: string | null;
  episode_number?: number | null;
}

/** Providers routinely omit episode names, and an empty title is the stored
 *  "unnamed" marker. The UI owns the fallback so it follows the locale:
 *  unnamed episodes render `Episode {n}`, everything else stays `null`. */
export function itemDisplayTitle(item: TitleSource): string | null {
  if (item.title) return item.title;
  if (item.episode_number != null) return strings.show.episodeTitle(item.episode_number);
  return null;
}

/** Only the home feed's up-next payload sets these fields. */
export interface EpisodeContextSource {
  show_title?: string | null;
  season_number?: number | null;
  episode_number?: number | null;
}

/** `Show · S2E5`, or null unless all three parts are present. One helper so two
 *  rails cannot label the same episode differently. */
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
