import { describe, expect, it } from "vitest";
import {
  extractYear,
  fileExtension,
  formatCodec,
  formatProvider,
  formatRelativeTime,
  formatRemaining,
  formatTime,
  genreLabel,
  titleCase,
} from "@/lib/format";
import { localizedLabel, stringsForLocale } from "@/lib/strings";
import type { LocaleCode } from "@/lib/i18n/locales";

describe("formatRemaining", () => {
  it("formats minutes left", () => {
    expect(formatRemaining(118, 0.9)).toBe("12m");
    expect(formatRemaining(118, 0)).toBe("1h 58m");
  });

  it("formats hours and minutes", () => {
    expect(formatRemaining(130, 0.5)).toBe("1h 5m");
    expect(formatRemaining(120, 0.5)).toBe("1h");
  });

  it("never goes negative", () => {
    expect(formatRemaining(90, 2)).toBe("0m");
  });
});

describe("formatTime", () => {
  it("formats mm:ss and h:mm:ss", () => {
    expect(formatTime(0)).toBe("00:00");
    expect(formatTime(754)).toBe("12:34");
    expect(formatTime(2_590)).toBe("43:10");
    expect(formatTime(3_661)).toBe("1:01:01");
  });

  it("never goes negative", () => {
    expect(formatTime(-5)).toBe("00:00");
  });
});

describe("extractYear", () => {
  it("extracts the year from a full release date", () => {
    expect(extractYear("2015-06-01")).toBe(2015);
    expect(extractYear("1999-12-31")).toBe(1999);
  });

  it("returns null for empty or unparsable values", () => {
    expect(extractYear(null)).toBeNull();
    expect(extractYear("")).toBeNull();
    expect(extractYear("not-a-date")).toBeNull();
  });
});

describe("formatCodec", () => {
  it("maps known codecs to human-readable labels", () => {
    expect(formatCodec("h264")).toBe("H.264");
    expect(formatCodec("hevc")).toBe("H.265");
    expect(formatCodec("aac")).toBe("AAC");
  });

  it("uppercases unknown codecs", () => {
    expect(formatCodec("vp8")).toBe("VP8");
    expect(formatCodec(null)).toBeNull();
  });
});

describe("formatProvider", () => {
  it("maps provider keys to brand labels", () => {
    expect(formatProvider("tmdb")).toBe("TMDb");
    expect(formatProvider("itunes")).toBe("iTunes");
    expect(formatProvider("musicbrainz")).toBe("MusicBrainz");
  });

  it("falls back to title-casing unknown providers", () => {
    expect(formatProvider("custom source")).toBe("Custom Source");
    expect(formatProvider(null)).toBeNull();
  });
});

describe("fileExtension", () => {
  it("extracts the uppercased extension from a media path", () => {
    expect(fileExtension("/media/movies/foo.mkv")).toBe("MKV");
    expect(fileExtension("movie.mp4")).toBe("MP4");
  });

  it("returns null without a dotted extension", () => {
    expect(fileExtension("/media/movies/noext")).toBeNull();
    expect(fileExtension(null)).toBeNull();
  });
});

describe("titleCase", () => {
  it("capitalizes each word of a lowercase string", () => {
    expect(titleCase("action")).toBe("Action");
    expect(titleCase("science fiction")).toBe("Science Fiction");
    expect(titleCase("documentary")).toBe("Documentary");
  });

  it("keeps the TV acronym uppercase", () => {
    expect(titleCase("tv movie")).toBe("TV Movie");
  });

  it("handles empty and whitespace-only input", () => {
    expect(titleCase("")).toBe("");
    expect(titleCase("   ")).toBe("");
  });
});

describe("genreLabel", () => {
  it("selects the localized label by canonical key and falls back to the server name", () => {
    expect(genreLabel("science_fiction", "Science Fiction")).toBe("Science Fiction");
    expect(genreLabel("open_shoegaze", "Shoegaze")).toBe("Shoegaze");
    expect(genreLabel("open_neo_noir", "neo-noir")).toBe("Neo-noir");
  });

  it("has a label for every canonical key in every shipped locale", () => {
    const keys = [
      "action", "adventure", "animation", "comedy", "crime", "documentary",
      "drama", "family", "fantasy", "history", "horror", "music", "mystery",
      "romance", "science_fiction", "tv_movie", "thriller", "war", "western",
      "action_adventure", "kids", "news", "reality", "sci_fi_fantasy", "soap",
      "talk", "war_politics", "suspense", "mini_series", "anime", "children",
      "game_show",
    ];
    const locales: LocaleCode[] = ["en", "ar", "de", "es", "fr", "pt"];
    for (const locale of locales) {
      const labels = stringsForLocale(locale).genreNames;
      for (const key of keys) {
        expect(localizedLabel(labels, key, ""), `${locale} missing ${key}`).not.toBe("");
      }
    }
    expect(stringsForLocale("ar").genreNames.action).toBe("أكشن");
    expect(stringsForLocale("ar").genreNames.thriller).toBe("إثارة");
    expect(stringsForLocale("ar").genreNames.horror).toBe("رعب");
  });
});

describe("formatRelativeTime", () => {
  it("renders recent events in seconds", () => {
    expect(formatRelativeTime(Math.floor(Date.now() / 1000) - 30)).toMatch(/seconds? ago/);
  });

  it("renders the current moment as now", () => {
    // Fixed reference time — comparing two Date.now() calls flaked whenever
    // they straddled a second boundary.
    expect(formatRelativeTime(1_700_000_000, "en", 1_700_000_000_000)).toBe("now");
  });

  it("renders a moment a minute ago", () => {
    expect(formatRelativeTime(1_700_000_000, "en", 1_700_000_060_000)).toBe("1 minute ago");
  });

  it("renders future timestamps as 'in …', never 'now'", () => {
    // 24 hours ahead — the download-expiry case.
    expect(formatRelativeTime(1_700_086_400, "en", 1_700_000_000_000)).toBe("tomorrow");
    expect(formatRelativeTime(1_700_007_200, "en", 1_700_000_000_000)).toBe("in 2 hours");
  });
});
