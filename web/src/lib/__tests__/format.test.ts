import { describe, expect, it } from "vitest";
import { formatRelativeTime, formatTime } from "@/lib/format";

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
});
