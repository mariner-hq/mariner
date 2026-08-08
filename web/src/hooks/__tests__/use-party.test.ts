import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { usePartyContext, useRemoteNowPlaying } from "@/hooks/use-party";

describe("use-party hooks", () => {
  it("usePartyContext returns the session context", () => {
    const { result } = renderHookWithProvider(() => usePartyContext());
    const party = result.current.data;
    expect(party?.attendees.length).toBeGreaterThan(0);
    expect(party?.duration).toBeGreaterThan(0);
  });

  it("useRemoteNowPlaying returns the now-playing card", () => {
    const { result } = renderHookWithProvider(() => useRemoteNowPlaying());
    expect(result.current.data?.title).toBeDefined();
  });
});
