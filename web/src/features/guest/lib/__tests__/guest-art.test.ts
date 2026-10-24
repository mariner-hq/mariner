import { describe, expect, it } from "vitest";
import { guestArtUrl, withGuestArt } from "@/features/guest/lib/guest-art";

describe("guestArtUrl", () => {
  it("rewrites a session-gated api image route onto the guest route", () => {
    expect(guestArtUrl("tok-1", "/api/v1/items/abc/images/poster")).toBe(
      "/api/v1/share/tok-1/items/abc/images/poster",
    );
    expect(guestArtUrl("tok-1", "/api/v1/shows/xyz/images/backdrop")).toBe(
      "/api/v1/share/tok-1/shows/xyz/images/backdrop",
    );
  });

  it("passes through null and non-api urls", () => {
    expect(guestArtUrl("tok-1", null)).toBeNull();
    expect(guestArtUrl("tok-1", undefined)).toBeNull();
    expect(guestArtUrl("tok-1", "https://cdn.example/poster.jpg")).toBe(
      "https://cdn.example/poster.jpg",
    );
  });
});

describe("withGuestArt", () => {
  it("rewrites poster and backdrop, leaving other fields intact", () => {
    const result = withGuestArt("tok-1", {
      id: "i-1",
      title: "A Movie",
      poster_url: "/api/v1/items/i-1/images/poster",
      backdrop_url: null,
    });
    expect(result).toEqual({
      id: "i-1",
      title: "A Movie",
      poster_url: "/api/v1/share/tok-1/items/i-1/images/poster",
      backdrop_url: null,
    });
  });
});
