import { describe, expect, it, vi } from "vitest";
import { selectHomeRoom, selectHomeSpotlight, watchProgress } from "@/features/home/lib/home-spotlight";
import { makeItem, makeLibrary, makeMovieEntry } from "@/test/factories";
import type { components } from "@/types/api";

type Feed = components["schemas"]["HomeResponse"];
const video = makeLibrary();
const music = makeLibrary({ id: "music", type: "music" });

function feed(overrides: Partial<Feed>): Feed {
  return {
    libraries: [video, music],
    featured: [],
    continue_watching: [],
    up_next: [],
    favorites: [],
    recently_added: [],
    ...overrides,
  };
}

describe("Hearth selection", () => {
  it("rotates the default pick at UTC midnight", () => {
    const first = makeMovieEntry({ id: "one" });
    const second = makeMovieEntry({ id: "two" });
    const pool = feed({ featured: [first, second] });
    const clock = vi.spyOn(Date, "now");
    try {
      clock.mockReturnValue(Date.parse("1970-01-01T23:59:59.999Z"));
      expect(selectHomeSpotlight(pool).featured).toBe(first);
      clock.mockReturnValue(Date.parse("1970-01-02T00:00:00Z"));
      expect(selectHomeSpotlight(pool).featured).toBe(second);
    } finally {
      clock.mockRestore();
    }
  });

  it("uses a single daily pick across the combined featured pool", () => {
    const first = makeMovieEntry({ id: "one" });
    const second = makeMovieEntry({ id: "two" });
    const pool = feed({ featured: [first, second] });
    expect(selectHomeSpotlight(pool, 0).featured).toBe(first);
    expect(selectHomeSpotlight(pool, 1).featured).toBe(second);
    expect(selectHomeSpotlight(pool, 2).featured).toBe(first);
  });

  it("separates music from video and preserves the server's resume order", () => {
    const cursor = { position_seconds: 30, duration_seconds: 90 };
    const song = makeItem({ id: "song", library_id: music.id, ...cursor });
    const missing = makeItem({ id: "missing", missing_since: 10, ...cursor });
    const first = makeItem({ id: "first", ...cursor });
    const second = makeItem({ id: "second", ...cursor });
    const result = selectHomeSpotlight(feed({ continue_watching: [song, missing, first, second] }));

    expect(result.resume).toBe(first);
    expect(result.musicResume).toBe(song);
  });

  it("uses up next before discovery and skips a completed resume position", () => {
    const finished = makeItem({ position_seconds: 90, duration_seconds: 90 });
    const next = makeItem({ id: "next" });
    const entry = makeMovieEntry({ id: "featured" });
    expect(watchProgress(finished)).toBeNull();
    expect(selectHomeSpotlight(feed({ continue_watching: [finished], up_next: [next], featured: [entry] })).next).toBe(next);
    expect(selectHomeSpotlight(feed({ featured: [entry] })).featured).toBe(entry);
  });

  it("chooses a live room ahead of a lobby without reordering either group", () => {
    const room = { item_id: "title", item_title: "Movie", created_by_name: "Maya", poster_url: "/poster.jpg", seat_count: 2 };
    const lobby = { ...room, id: "one", state: "lobby" };
    const live = { ...room, id: "two", state: "live" };
    expect(selectHomeRoom([lobby, live, { ...live, id: "three" }])).toBe(live);
    expect(selectHomeRoom([lobby])).toBe(lobby);
  });
});
