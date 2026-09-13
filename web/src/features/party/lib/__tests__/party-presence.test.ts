import { describe, expect, it } from "vitest";
import { isSeatPresent, readyGate } from "@/features/party/lib/party-presence";

const seat = (user_id: string, ready: boolean, connected: boolean) => ({ user_id, ready, connected });

describe("isSeatPresent", () => {
  it("counts a connected seat and the caller's own seat, never another away seat", () => {
    expect(isSeatPresent(seat("u-2", false, true), "u-1")).toBe(true);
    expect(isSeatPresent(seat("u-1", false, false), "u-1")).toBe(true);
    expect(isSeatPresent(seat("u-2", false, false), "u-1")).toBe(false);
  });
});

describe("readyGate", () => {
  it("ignores a departed seat for both the two-seat floor and the ready count", () => {
    const seats = [seat("u-1", true, true), seat("u-2", true, true), seat("u-3", false, false)];

    expect(readyGate(seats, "u-1")).toEqual({ presentCount: 2, readyCount: 2 });
  });

  it("does not let a departed ready seat satisfy the gate", () => {
    const seats = [seat("u-1", false, true), seat("u-2", true, false)];

    expect(readyGate(seats, "u-1")).toEqual({ presentCount: 1, readyCount: 0 });
  });
});
