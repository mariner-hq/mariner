import { describe, expect, it } from "vitest";
import { parsePartyRoomEvent, partyEventsUrl } from "@/features/party/lib/party-types";

const transport = {
  playing: true,
  position_seconds: 123.4,
  paused_by: null,
  session: { session_id: "sess-1", session_start_seconds: 0, tier_names: ["1080p"] },
};

const seats = [
  { user_id: "u-1", display_name: "Alice", ready: true, connected: true },
  { user_id: "u-2", display_name: "Bob", ready: false, connected: false },
];

describe("parsePartyRoomEvent", () => {
  it("parses party.updated with seats/state/transport", () => {
    const parsed = parsePartyRoomEvent({
      event: "party.updated",
      state: "live",
      seats,
      transport: null,
    });
    expect(parsed).toEqual({ event: "party.updated", state: "live", seats, transport: null });
  });

  it("parses party.transport", () => {
    const parsed = parsePartyRoomEvent({ event: "party.transport", transport });
    expect(parsed).toEqual({ event: "party.transport", transport });
  });

  it("parses party.live", () => {
    const parsed = parsePartyRoomEvent({ event: "party.live", transport });
    expect(parsed).toEqual({ event: "party.live", transport });
  });

  it("parses party.ended with its reason", () => {
    expect(parsePartyRoomEvent({ event: "party.ended", reason: "item_completed" })).toEqual({
      event: "party.ended",
      reason: "item_completed",
    });
  });

  it("rejects malformed payloads", () => {
    expect(parsePartyRoomEvent(null)).toBeNull();
    expect(parsePartyRoomEvent("party.transport")).toBeNull();
    expect(parsePartyRoomEvent({})).toBeNull();
    expect(parsePartyRoomEvent({ event: "party.transport", transport: null })).toBeNull();
    expect(parsePartyRoomEvent({ event: "party.updated", state: "live" })).toBeNull();
    expect(parsePartyRoomEvent({ event: "party.updated", state: "gone", seats: [] })).toBeNull();
    expect(parsePartyRoomEvent({ event: "party.ended", reason: "evicted" })).toBeNull();
    expect(parsePartyRoomEvent({ event: "party.ended", reason: "ended" })).toBeNull();
    expect(parsePartyRoomEvent({ event: "scan.started", library_id: "x" })).toBeNull();
  });

  it("builds the per-party SSE url", () => {
    expect(partyEventsUrl("p-1")).toBe("/api/v1/parties/p-1/events");
  });
});
