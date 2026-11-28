import { describe, expect, it } from "vitest";
import {
  extractYear,
  fileExtension,
  formatCodec,
  formatProvider,
  formatRelativeTime,
  formatRemaining,
  formatTime,
  titleCase,
} from "@/lib/format";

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

describe("formatRelativeTime", () => {
  it("renders recent events in seconds", () => {
    expect(formatRelativeTime(Math.floor(Date.now() / 1000) - 30)).toMatch(/seconds? ago/);
  });

  it("renders the current moment as now", () => {
    // Fixed reference time — the old test compared two Date.now() calls and
    // flaked whenever they straddled a second boundary.
    expect(formatRelativeTime(1_700_000_000, "en", 1_700_000_000_000)).toBe("now");
  });

  it("renders a moment a minute ago", () => {
    expect(formatRelativeTime(1_700_000_000, "en", 1_700_000_060_000)).toBe("1 minute ago");
  });

  it("renders future timestamps as 'in …', never 'now'", () => {
    // 24 hours ahead — the download-expiry case that used to show "now".
    expect(formatRelativeTime(1_700_086_400, "en", 1_700_000_000_000)).toBe("tomorrow");
    expect(formatRelativeTime(1_700_007_200, "en", 1_700_000_000_000)).toBe("in 2 hours");
  });
});
