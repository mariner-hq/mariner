import { describe, expect, it } from "vitest";
import {
  shouldBlockPartyTraversal,
  shouldBlockPartyLobbyTraversal,
} from "@/features/party/lib/party-leave-guard";

describe("shouldBlockPartyTraversal", () => {
  const base = { action: "BACK" as const, partyActive: true, partyLive: true, isMini: false, leaveHandled: false };

  it("blocks a BACK/FORWARD traversal out of the live full player", () => {
    expect(shouldBlockPartyTraversal({ ...base, action: "BACK" })).toBe(true);
    expect(shouldBlockPartyTraversal({ ...base, action: "FORWARD" })).toBe(true);
  });

  it("never blocks app-initiated PUSH/REPLACE navigations (the chrome exits run their own confirm)", () => {
    expect(shouldBlockPartyTraversal({ ...base, action: "PUSH" })).toBe(false);
    expect(shouldBlockPartyTraversal({ ...base, action: "REPLACE" })).toBe(false);
    expect(shouldBlockPartyTraversal({ ...base, action: "GO" })).toBe(false);
  });

  it("lets a confirmed leave's own navigation through", () => {
    expect(shouldBlockPartyTraversal({ ...base, leaveHandled: true })).toBe(false);
  });

  it("leaves solo playback, the mini player, and non-live rooms alone", () => {
    expect(shouldBlockPartyTraversal({ ...base, partyActive: false })).toBe(false);
    expect(shouldBlockPartyTraversal({ ...base, partyLive: false })).toBe(false);
    expect(shouldBlockPartyTraversal({ ...base, isMini: true })).toBe(false);
  });
});

describe("shouldBlockPartyLobbyTraversal", () => {
  const base = {
    action: "BACK" as const,
    armedInLobby: true,
    leaveHandled: false,
    partyId: "p-1",
  };
  const ownPlayer = { pathname: "/player/item-9", partyId: "p-1" };
  const elsewhere = { pathname: "/movies", partyId: null };
  const otherParty = { pathname: "/party/p-2", partyId: "p-2" };

  it("blocks a BACK/FORWARD traversal out of the armed pre-live lobby", () => {
    expect(shouldBlockPartyLobbyTraversal({ ...base, action: "BACK" })).toBe(true);
    expect(shouldBlockPartyLobbyTraversal({ ...base, action: "FORWARD" })).toBe(true);
  });

  it("never blocks without an armed seat (live-hub visitor, non-member, loading)", () => {
    expect(shouldBlockPartyLobbyTraversal({ ...base, armedInLobby: false })).toBe(false);
  });

  it("lets a confirmed leave's own navigation through", () => {
    expect(shouldBlockPartyLobbyTraversal({ ...base, leaveHandled: true, next: elsewhere })).toBe(false);
  });

  it("blocks in-app PUSH/REPLACE links out of the armed lobby (rail, logo, another party)", () => {
    expect(shouldBlockPartyLobbyTraversal({ ...base, action: "PUSH", next: elsewhere })).toBe(true);
    expect(shouldBlockPartyLobbyTraversal({ ...base, action: "REPLACE", next: otherParty })).toBe(true);
    expect(shouldBlockPartyLobbyTraversal({ ...base, action: "GO", next: elsewhere })).toBe(true);
  });

  it("lets the room's own surfaces through (live auto-punt, same-room nav row)", () => {
    expect(shouldBlockPartyLobbyTraversal({ ...base, action: "PUSH", next: ownPlayer })).toBe(false);
    expect(
      shouldBlockPartyLobbyTraversal({ ...base, action: "PUSH", next: { ...ownPlayer, partyId: "p-2" } }),
    ).toBe(true);
    // Re-navigating to the lobby the caller is ALREADY on (the nav
    // indicator's row for this room) is staying — never a leave prompt.
    expect(
      shouldBlockPartyLobbyTraversal({ ...base, action: "PUSH", next: { pathname: "/party/p-1", partyId: "p-1" } }),
    ).toBe(false);
    expect(
      shouldBlockPartyLobbyTraversal({ ...base, action: "PUSH", next: { pathname: "/party/p-2", partyId: "p-2" } }),
    ).toBe(true);
  });
});
