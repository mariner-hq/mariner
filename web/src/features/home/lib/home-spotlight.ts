import { isTvEntry } from "@/lib/library-item";
import type { components } from "@/types/api";

type Feed = components["schemas"]["HomeResponse"];
type Item = components["schemas"]["ItemSummaryResponse"];
type Party = components["schemas"]["PartySummaryResponse"];

export function watchProgress(item: Item) {
  const { position_seconds: position, duration_seconds: duration } = item;
  if (
    position == null || !Number.isFinite(position) || position <= 0 ||
    duration == null || !Number.isFinite(duration) || duration <= position
  ) return null;

  return { fraction: position / duration, remaining: duration - position };
}

export function videoFeed(feed: Feed): Feed {
  const music = new Set(feed.libraries.filter(({ type }) => type === "music").map(({ id }) => id));
  const video = (item: Item) => !music.has(item.library_id);
  return {
    ...feed,
    libraries: feed.libraries.filter(({ type }) => type !== "music"),
    featured: feed.featured.filter((entry) => entry.kind !== "music"),
    recently_added: feed.recently_added.filter(({ library }) => library.type !== "music"),
    continue_watching: feed.continue_watching.filter(video),
    favorites: feed.favorites.filter(video),
  };
}

// A UTC day keeps the same ordered pool in sync across time zones and DST.
const DAY_MS = 24 * 60 * 60 * 1000;

export function selectHomeSpotlight(feed: Feed, day = Math.floor(Date.now() / DAY_MS)) {
  const libraries = new Map(feed.libraries.map((library) => [library.id, library]));
  const playable = (item: Item) => item.missing_since == null && libraries.has(item.library_id);
  const music = (item: Item) => playable(item) && libraries.get(item.library_id)?.type === "music";
  const video = (item: Item) => {
    const type = libraries.get(item.library_id)?.type;
    return item.missing_since == null && (type === "movie" || type === "tv");
  };

  const resume = feed.continue_watching.find((item) => video(item) && watchProgress(item));
  const next = resume ? undefined : feed.up_next.find(video);
  const candidates = resume || next ? [] : feed.featured.filter((entry) => {
    if (isTvEntry(entry)) return true;
    return entry.kind === "movie" && video(entry.item);
  });

  const featured = candidates.length ? candidates[day % candidates.length] : undefined;
  const musicLibrary = feed.libraries.find((library) => library.type === "music");
  const musicResume = feed.continue_watching.find((item) => music(item) && watchProgress(item));
  const recentMusic = musicResume ? undefined : feed.recently_added
    .filter((row) => row.library.type === "music")
    .flatMap((row) => row.recently_added)
    .find((entry) => entry.kind === "music" && music(entry.item));
  const newestTrack = recentMusic?.kind === "music" ? recentMusic.item : undefined;
  const favoriteTrack = musicResume || newestTrack ? undefined : feed.favorites.find(music);

  return { resume, next, featured, musicLibrary, musicResume, newestTrack, favoriteTrack };
}

export function selectHomeRoom(parties: readonly Party[] | undefined) {
  return parties?.find((party) => party.state === "live")
    ?? parties?.find((party) => party.state === "lobby");
}
