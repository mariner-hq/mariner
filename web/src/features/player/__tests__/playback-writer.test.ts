import { describe, expect, it, vi } from "vitest";
import { playbackWriter } from "@/features/player/lib/playback-writer";
import { snapshot } from "./playback-snapshot";

const sample = (positionSeconds: number) => ({ positionSeconds, durationSeconds: 100 });
const accepted = (position: number, revision: number) => ({
  ...snapshot({
    position_seconds: position, duration_seconds: 100, completed: position >= 95,
    media_item_id: "item", updated_at: 0,
  }, revision),
  outcome: "applied" as const,
});

describe("playbackWriter", () => {
  it.each([false, true])("protects a natural end from a late pause before replay (renewing: %s)", async (renewing) => {
    let release = () => {};
    const held = new Promise<void>(resolve => { release = resolve; });
    const send = vi.fn().mockImplementationOnce(async () => {
      await held;
      return accepted(90, 1);
    }).mockResolvedValueOnce(accepted(100, 2)).mockResolvedValueOnce(accepted(12, 3));
    const writer = playbackWriter({ ...snapshot(), launch_id: "first" }, send, vi.fn());
    writer.begin();
    writer.mutate(sample(90));
    if (renewing) writer.resume(async () => ({ ...snapshot(), launch_id: "next" }));
    writer.mutate({ ...sample(100), naturalEnd: true });
    writer.mutate(sample(98));
    writer.restart(true);
    writer.mutate(sample(12));
    release();
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(3);
    expect(send).toHaveBeenNthCalledWith(2, expect.objectContaining({
      intent: "progress", position_seconds: 100, base_revision: 1,
    }));
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({
      intent: "replay", position_seconds: 12, base_revision: 2,
    }));
  });

  it("lets the server apply a zero percent floor", async () => {
    const send = vi.fn().mockResolvedValue(accepted(0, 1));
    const writer = playbackWriter(snapshot(), send, vi.fn());
    writer.mutate(sample(0));
    expect(send).not.toHaveBeenCalled();
    writer.begin();
    writer.mutate(sample(0));
    await writer.retry();
    expect(send).toHaveBeenCalledWith(expect.objectContaining({ position_seconds: 0 }));
  });

  it("reports an outage once while keeping the original command for retry", async () => {
    const send = vi.fn().mockRejectedValue(new TypeError("offline"));
    const events = { failed: vi.fn(), settled: vi.fn(), overflow: vi.fn() };
    const writer = playbackWriter(snapshot(), send, vi.fn(), events);
    writer.mutate(sample(30));
    await writer.retry();
    await writer.retry();
    expect(events.failed).toHaveBeenCalledOnce();
    expect(writer.outstanding()).toBe(true);
    send.mockResolvedValue(accepted(30, 1));
    await writer.retry();
    expect(writer.outstanding()).toBe(false);
  });

  it("preserves a rewatch finish when discovery confirms its original completed revision", async () => {
    const send = vi.fn().mockResolvedValueOnce(accepted(96, 2)).mockResolvedValueOnce(accepted(6, 3));
    const initial = snapshot(accepted(100, 1).state, 1);
    const writer = playbackWriter({ ...initial, launch_id: "first" }, send, vi.fn());
    writer.begin();
    writer.resume(async () => ({ ...initial, launch_id: "renewed" }));
    writer.mutate(sample(96));
    writer.restart(true);
    writer.mutate(sample(6));
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(2);
    expect(send).toHaveBeenNthCalledWith(1, expect.objectContaining({ intent: "replay", position_seconds: 96, base_revision: 1 }));
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ intent: "replay", position_seconds: 6, base_revision: 2 }));
  });

  it.each([14, 15])("bounds both renewal tails with %i earlier boundaries", async (count) => {
    let revision = 0;
    const send = vi.fn(async () => accepted(++revision === 1 ? 70 : 99, revision));
    const events = { overflow: vi.fn(), settled: vi.fn() };
    const writer = playbackWriter({ ...snapshot(), launch_id: "first" }, send, vi.fn(), events);
    writer.mutate(sample(70));
    for (let i = 0; i < count; i++) {
      writer.mutate(sample(99));
      writer.restart(true);
    }
    writer.mutate(sample(99));
    writer.resume(async () => ({ ...snapshot(), launch_id: "renewed" }));
    writer.mutate(sample(99));
    writer.restart(true);
    expect(events.overflow).toHaveBeenCalledTimes(count === 14 ? 0 : 1);
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(count + 2);
    expect(writer.outstanding()).toBe(false);
  });

  it("keeps every deliberate replay after the remote completion during overlapping renewals", async () => {
    const send = vi.fn().mockResolvedValueOnce(accepted(100, 3)).mockResolvedValueOnce(accepted(6, 4));
    const writer = playbackWriter({ ...snapshot(null, 1), launch_id: "first" }, send, vi.fn());
    writer.begin();
    writer.resume(async () => ({ ...accepted(99, 2), launch_id: "second" }));
    writer.mutate(sample(98));
    writer.restart(true);
    writer.mutate(sample(100));
    writer.resume(async () => ({ ...accepted(99, 2), launch_id: "third" }));
    writer.restart(true);
    writer.mutate(sample(6));
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(2);
    expect(send).toHaveBeenNthCalledWith(1, expect.objectContaining({
      intent: "replay", position_seconds: 100, base_revision: 2, launch_id: "third",
    }));
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ intent: "replay", position_seconds: 6, base_revision: 3 }));
  });

  it("drops both old tails when an ambiguous finish is confirmed after renewal", async () => {
    const send = vi.fn()
      .mockRejectedValueOnce(new TypeError("lost"))
      .mockRejectedValueOnce(new TypeError("lost"))
      .mockResolvedValueOnce({ ...accepted(96, 2), outcome: "duplicate" })
      .mockResolvedValueOnce(accepted(6, 3));
    const writer = playbackWriter({ ...snapshot(null, 1), launch_id: "first" }, send, vi.fn());
    writer.begin();
    writer.mutate(sample(96));
    writer.mutate(sample(97));
    writer.resume(async () => ({ ...snapshot(null, 1), launch_id: "renewed" }));
    writer.mutate(sample(99));
    writer.restart(true);
    writer.mutate(sample(6));
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(4);
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ intent: "replay", position_seconds: 6, base_revision: 2 }));
    expect(writer.outstanding()).toBe(false);
  });

  it.each([false, true])("honors restart during discovery of a remote completion (prior tail: %s)", async (tail) => {
    const send = vi.fn().mockResolvedValueOnce(accepted(6, 3)).mockResolvedValueOnce(accepted(96, 4));
    const writer = playbackWriter({ ...snapshot(null, 1), launch_id: "first" }, send, vi.fn());
    writer.begin();
    writer.resume(async () => ({ ...accepted(99, 2), launch_id: "renewed" }));
    if (tail) writer.mutate(sample(98));
    writer.restart(true);
    writer.mutate(sample(6));
    await writer.retry();
    writer.mutate(sample(96));
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(2);
    expect(send).toHaveBeenNthCalledWith(1, expect.objectContaining({
      intent: "replay", position_seconds: 6, base_revision: 2, launch_id: "renewed",
    }));
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ intent: "progress", position_seconds: 96 }));
    expect(writer.outstanding()).toBe(false);
  });

  it.each([false, true])("keeps a queued finish behind an ambiguous save through renewal (extra tail: %s)", async (tail) => {
    const send = vi.fn()
      .mockRejectedValueOnce(new TypeError("lost"))
      .mockRejectedValueOnce(new TypeError("lost"))
      .mockResolvedValueOnce({ ...accepted(70, 2), outcome: "duplicate" })
      .mockResolvedValueOnce(accepted(97, 3))
      .mockResolvedValueOnce(accepted(6, 4));
    const writer = playbackWriter({ ...snapshot(null, 1), launch_id: "first" }, send, vi.fn());
    writer.begin();
    writer.mutate(sample(70));
    writer.mutate(sample(97));
    writer.resume(async () => ({ ...snapshot(null, 1), launch_id: "renewed" }));
    if (tail) writer.mutate(sample(99));
    writer.restart(true);
    writer.mutate(sample(6));
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(5);
    expect(send.mock.calls[2]).toEqual(send.mock.calls[0]);
    expect(send).toHaveBeenNthCalledWith(4, expect.objectContaining({ intent: "progress", position_seconds: 97, base_revision: 2 }));
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ intent: "replay", position_seconds: 6, base_revision: 3 }));
    expect(writer.outstanding()).toBe(false);
  });

  it("drains a finish even if the restarted viewing has no checkpoint yet", async () => {
    const send = vi.fn().mockResolvedValueOnce(accepted(100, 1)).mockResolvedValueOnce(accepted(12, 2));
    const writer = playbackWriter({ ...snapshot(), launch_id: "first" }, send, vi.fn());
    writer.resume(async () => ({ ...snapshot(), launch_id: "renewed" }));
    writer.begin();
    writer.mutate(sample(100));
    writer.restart(false);
    writer.mutate(sample(99)); // late pause from the previous element
    await writer.retry();
    expect(send).toHaveBeenCalledOnce();
    writer.begin();
    writer.mutate(sample(12));
    await writer.retry();
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ intent: "replay", base_revision: 1 }));
  });

  it("drops the renewed tail when the preceding pause credits the same viewing", async () => {
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const send = vi.fn().mockImplementationOnce(async () => {
      await held;
      return accepted(96, 1);
    }).mockResolvedValueOnce(accepted(6, 2));
    const writer = playbackWriter({ ...snapshot(), launch_id: "first" }, send, vi.fn());
    writer.begin();
    writer.mutate(sample(96));
    writer.resume(async () => ({ ...snapshot(), launch_id: "renewed" }));
    writer.mutate(sample(99));
    writer.restart(true);
    writer.mutate(sample(6));
    release();
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(2);
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ intent: "replay", position_seconds: 6, base_revision: 1 }));
  });

  it.each([70, 96])("keeps a finish queued behind %i% in its original viewing during renewal", async (position) => {
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const send = vi.fn().mockImplementationOnce(async () => {
      await held;
      return accepted(position, 1);
    });
    if (position === 70) send.mockResolvedValueOnce(accepted(97, 2));
    send.mockResolvedValueOnce(accepted(6, position === 70 ? 3 : 2));
    const writer = playbackWriter({ ...snapshot(), launch_id: "first" }, send, vi.fn());
    writer.begin();
    writer.mutate(sample(position));
    writer.mutate(sample(97));
    writer.resume(async () => ({ ...snapshot(), launch_id: "renewed" }));
    writer.mutate(sample(99));
    writer.restart(true);
    writer.mutate(sample(6));
    release();
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(position === 70 ? 3 : 2);
    if (position === 70) expect(send).toHaveBeenNthCalledWith(2, expect.objectContaining({ position_seconds: 97 }));
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ intent: "replay", position_seconds: 6 }));
  });

  it.each([1, 2])("keeps an offline checkpoint exact when renewal returns revision %i", async (revision) => {
    const online = vi.spyOn(navigator, "onLine", "get").mockReturnValue(true);
    try {
      const send = vi.fn().mockResolvedValue(accepted(50, 2));
      const writer = playbackWriter({ ...snapshot(null, 1), launch_id: "first" }, send, vi.fn());
      writer.resume(async () => ({ ...snapshot(null, revision), launch_id: "renewed" }));
      online.mockReturnValue(false);
      writer.mutate(sample(50));
      online.mockReturnValue(true);
      await writer.retry();
      expect(send).toHaveBeenCalledWith(expect.objectContaining({ base_revision: 1 }));
      expect(send.mock.calls[0]?.[0]).not.toHaveProperty("launch_id");
    } finally {
      online.mockRestore();
    }
  });

  it("preserves a finish and restart while manual resume is registering", async () => {
    const send = vi.fn().mockResolvedValueOnce(accepted(96, 1)).mockResolvedValueOnce(accepted(6, 2));
    const writer = playbackWriter({ ...snapshot(), launch_id: "first" }, send, vi.fn());
    writer.resume(async () => ({ ...snapshot(), launch_id: "renewed" }));
    writer.begin();
    writer.mutate(sample(96));
    writer.restart(true);
    writer.mutate(sample(6));
    await writer.retry();
    expect(send).toHaveBeenNthCalledWith(1, expect.objectContaining({ intent: "progress", position_seconds: 96 }));
    expect(send).toHaveBeenNthCalledWith(2, expect.objectContaining({ intent: "replay", position_seconds: 6, base_revision: 1 }));
  });

  it("keeps another device's completion on manual resume until a deliberate restart", async () => {
    const send = vi.fn().mockResolvedValue(accepted(10, 2));
    const writer = playbackWriter({ ...snapshot(), launch_id: "first" }, send, vi.fn());
    writer.resume(async () => ({ ...accepted(96, 1), launch_id: "renewed" }));
    writer.begin();
    writer.mutate(sample(99));
    await writer.retry();
    expect(send).not.toHaveBeenCalled();
    writer.restart(true);
    writer.mutate(sample(10));
    await writer.retry();
    expect(send).toHaveBeenCalledWith(expect.objectContaining({ intent: "replay", base_revision: 1 }));
  });

  it("keeps the acknowledged replay base when discovery precedes completion", async () => {
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const send = vi.fn().mockImplementationOnce(async () => {
      await held;
      return accepted(100, 1);
    }).mockResolvedValueOnce(accepted(12, 2)).mockResolvedValueOnce(accepted(98, 3));
    const writer = playbackWriter({ ...snapshot(), launch_id: "owner" }, send, vi.fn());
    writer.mutate(sample(100));
    writer.restart(false);
    writer.resume(async () => ({ ...snapshot(), launch_id: "older-base" }));
    writer.begin();
    writer.mutate(sample(12));
    release();
    await writer.retry();
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({
      intent: "replay", base_revision: 1, launch_id: "owner", position_seconds: 12,
    }));
    writer.mutate(sample(98));
    await writer.retry();
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ intent: "progress", base_revision: 2 }));
  });
  it("does not credit the credits twice when resume races a completed pause", async () => {
    const send = vi.fn().mockResolvedValueOnce(accepted(96, 1)).mockResolvedValueOnce(accepted(99, 2));
    const writer = playbackWriter({ ...snapshot(), launch_id: "first" }, send, vi.fn());
    writer.begin();
    writer.mutate(sample(96));
    writer.resume(async () => ({ ...accepted(96, 1), launch_id: "fresh" }));
    writer.mutate(sample(98));
    await writer.retry();
    writer.mutate(sample(100));
    await writer.retry();
    expect(send).toHaveBeenCalledOnce();
    writer.restart(true);
    writer.mutate(sample(99));
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(2);
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ intent: "replay", launch_id: "fresh" }));
  });
  it("uses only the confirmed revision for a checkpoint recorded offline", async () => {
    const online = vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
    try {
      const send = vi.fn().mockResolvedValue({ ...accepted(21, 3), outcome: "conflict" });
      const writer = playbackWriter({ ...snapshot(null, 2), launch_id: "pending" }, send, vi.fn());
      writer.mutate(sample(82));
      await writer.retry();
      expect(send).toHaveBeenCalledWith(expect.objectContaining({ base_revision: 2 }));
      expect(send.mock.calls[0]?.[0]).not.toHaveProperty("launch_id");
    } finally {
      online.mockRestore();
    }
  });

  it("only explicit resume renews a superseded launch and keeps local content time", async () => {
    const send = vi.fn().mockResolvedValueOnce({ ...snapshot(null, 2), outcome: "conflict" })
      .mockResolvedValueOnce(accepted(34, 3));
    const writer = playbackWriter({ ...snapshot(), launch_id: "old" }, send, vi.fn());
    writer.mutate(sample(30));
    await writer.retry();
    writer.begin();
    writer.reconnect();
    writer.mutate(sample(31));
    expect(send).toHaveBeenCalledOnce();
    writer.resume(async () => ({ ...snapshot(accepted(70, 2).state, 2), launch_id: "fresh" }));
    writer.mutate(sample(34));
    await writer.retry();
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({
      position_seconds: 34, base_revision: 2, launch_id: "fresh",
    }));
  });

  it("keeps the original base when another launch saves before a below-floor sample", async () => {
    const send = vi.fn().mockResolvedValueOnce({ ...accepted(40, 4), outcome: "below_floor" })
      .mockResolvedValueOnce(accepted(6, 5));
    const writer = playbackWriter({ ...snapshot(), launch_id: "pending" }, send, vi.fn());
    writer.mutate(sample(2));
    await writer.retry();
    writer.mutate(sample(6));
    await writer.retry();
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ position_seconds: 6, base_revision: 0 }));
  });

  it("uses the server's committed revision after overtaking an older writer", async () => {
    const send = vi.fn().mockResolvedValueOnce(accepted(40, 4)).mockResolvedValueOnce(accepted(32, 5));
    const writer = playbackWriter({ ...snapshot(), launch_id: "newer" }, send, vi.fn());
    writer.mutate(sample(40));
    await writer.retry();
    writer.mutate(sample(32));
    await writer.retry();
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ base_revision: 4, launch_id: "newer" }));
  });
  it("signals overflow once and drains the accepted prefix without mixing later viewings", async () => {
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    let revision = 0;
    const send = vi.fn(async () => {
      await held;
      return accepted(++revision === 1 ? 70 : 99, revision);
    });
    const events = { overflow: vi.fn(), settled: vi.fn() };
    const writer = playbackWriter(snapshot(), send, vi.fn(), events);
    writer.mutate(sample(70));
    for (let i = 0; i < 20; i++) {
      writer.mutate(sample(99));
      writer.restart(true);
    }
    writer.mutate(sample(22));
    expect(events.overflow).toHaveBeenCalledOnce();
    release();
    await writer.retry();
    expect(send).toHaveBeenCalledTimes(18);
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ position_seconds: 99, intent: "replay" }));
    expect(events.settled).toHaveBeenCalledOnce();
  });

  it("preserves consecutive viewing boundaries during one outage", async () => {
    const send = vi.fn().mockRejectedValueOnce(new TypeError()).mockRejectedValueOnce(new TypeError())
      .mockResolvedValueOnce(accepted(70, 1)).mockResolvedValueOnce(accepted(100, 2))
      .mockResolvedValueOnce(accepted(99, 3)).mockResolvedValueOnce(accepted(22, 4));
    const writer = playbackWriter(snapshot(), send, vi.fn());
    writer.mutate(sample(70));
    writer.mutate(sample(100));
    writer.restart(true);
    writer.mutate(sample(99));
    writer.restart(true);
    writer.mutate(sample(22));
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    await writer.retry();
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(6));
    expect(send.mock.calls.slice(3).map(([body]) => [body.intent, body.position_seconds])).toEqual([
      ["progress", 100], ["replay", 99], ["replay", 22],
    ]);
  });

  it("serializes samples, retries a lost acknowledgement unchanged, then drains only the newest sample", async () => {
    const send = vi.fn().mockRejectedValueOnce(new TypeError("lost ack"))
      .mockResolvedValueOnce({ ...accepted(31, 1), outcome: "duplicate" })
      .mockResolvedValueOnce(accepted(98, 2));
    const changed = vi.fn();
    const writer = playbackWriter(snapshot(), send, changed);
    writer.mutate(sample(31));
    writer.mutate(sample(60));
    writer.mutate(sample(98));
    expect(send).toHaveBeenCalledTimes(1);
    await vi.waitFor(() => expect(changed).toHaveBeenCalledTimes(2));
    expect(send.mock.calls[0]).toEqual(send.mock.calls[1]);
    expect(send).toHaveBeenNthCalledWith(3, expect.objectContaining({ base_revision: 1, position_seconds: 98 }));
    writer.mutate(sample(31));
    expect(send).toHaveBeenCalledTimes(3);
  });

  it.each(["conflict", "revoked"])("fences late web progress after %s", async (failure) => {
    const send = vi.fn().mockResolvedValue(failure === "revoked" ? undefined : { ...accepted(98, 2), outcome: "conflict" });
    const writer = playbackWriter(snapshot(null, 1), send, vi.fn());
    writer.mutate(sample(31));
    writer.mutate(sample(35));
    await new Promise((resolve) => setTimeout(resolve, 0));
    writer.begin();
    writer.mutate(sample(44));
    expect(send).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenCalledWith(expect.objectContaining({ intent: "progress", base_revision: 1 }));
  });

  it.each(["duplicate", "conflict"])("resolves an ambiguous command before newer samples on reconnect: %s", async (outcome) => {
    const send = vi.fn().mockRejectedValueOnce(new TypeError("lost ack"))
      .mockRejectedValueOnce(new TypeError("offline"))
      .mockResolvedValueOnce({ ...accepted(outcome === "duplicate" ? 31 : 98, 1), outcome })
      .mockResolvedValueOnce(accepted(70, 2));
    const changed = vi.fn();
    const writer = playbackWriter(snapshot(), send, changed);
    writer.mutate(sample(31));
    writer.mutate(sample(60));
    writer.mutate(sample(70));
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    await writer.retry();
    await vi.waitFor(() => expect(changed).toHaveBeenCalled());
    expect(send.mock.calls[2]).toEqual(send.mock.calls[0]);
    if (outcome === "duplicate") {
      expect(send).toHaveBeenNthCalledWith(4, expect.objectContaining({ base_revision: 1, position_seconds: 70 }));
    } else {
      writer.restart(true);
      writer.mutate(sample(80));
      expect(send).toHaveBeenCalledTimes(3);
    }
  });

  it("retries on a later tick even if there is no online event", async () => {
    const send = vi.fn().mockRejectedValueOnce(new TypeError()).mockRejectedValueOnce(new TypeError())
      .mockResolvedValueOnce(accepted(31, 1)).mockResolvedValueOnce(accepted(45, 2));
    const writer = playbackWriter(snapshot(), send, vi.fn());
    writer.mutate(sample(31));
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    writer.mutate(sample(45));
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(4));
    expect(send.mock.calls[2]).toEqual(send.mock.calls[0]);
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({ base_revision: 1, position_seconds: 45 }));
  });

  it.each(["applied", "duplicate"])("keeps a deliberate restart across a delayed %s completion", async (outcome) => {
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const send = vi.fn().mockImplementationOnce(async () => {
      await held;
      if (outcome === "duplicate") throw new TypeError("lost ack");
      return accepted(98, 1);
    });
    if (outcome === "duplicate") send.mockResolvedValueOnce({ ...accepted(98, 1), outcome });
    send.mockResolvedValueOnce(accepted(12, 2));
    const changed = vi.fn();
    const writer = playbackWriter(snapshot(), send, changed);
    writer.mutate(sample(98));
    writer.mutate(sample(100));
    writer.restart(false);
    writer.mutate(sample(99)); // late pause before the new play
    writer.begin();
    writer.mutate(sample(12));
    expect(send).toHaveBeenCalledTimes(1);
    release();
    await vi.waitFor(() => expect(changed).toHaveBeenCalledTimes(2));
    if (outcome === "duplicate") expect(send.mock.calls[0]).toEqual(send.mock.calls[1]);
    expect(send).toHaveBeenCalledTimes(outcome === "duplicate" ? 3 : 2);
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({
      intent: "replay", base_revision: 1, position_seconds: 12,
    }));
  });

  it.each([false, true])("saves queued completion before replay behind a held tick (lost ack: %s)", async (lost) => {
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const send = vi.fn().mockImplementationOnce(async () => {
      await held;
      return accepted(70, 1);
    });
    if (lost) send.mockRejectedValueOnce(new TypeError("lost completion"));
    send.mockResolvedValueOnce({ ...accepted(98, 2), outcome: lost ? "duplicate" : "applied" })
      .mockResolvedValueOnce(accepted(18, 3));
    const changed = vi.fn();
    const writer = playbackWriter(snapshot(), send, changed);
    writer.mutate(sample(70));
    writer.mutate(sample(98));
    writer.restart(false);
    writer.begin();
    writer.mutate(sample(7));
    writer.mutate(sample(18));
    release();
    await vi.waitFor(() => expect(changed).toHaveBeenCalledTimes(3));
    expect(send).toHaveBeenNthCalledWith(2, expect.objectContaining({
      intent: "progress", base_revision: 1, position_seconds: 98,
    }));
    if (lost) expect(send.mock.calls[1]).toEqual(send.mock.calls[2]);
    expect(send).toHaveBeenLastCalledWith(expect.objectContaining({
      intent: "replay", base_revision: 2, position_seconds: 18,
    }));
  });

  it("requires actual play to reopen a known completion and keeps replay intent below the floor", async () => {
    const done = accepted(98, 4);
    const send = vi.fn().mockResolvedValueOnce({ ...done, outcome: "below_floor" })
      .mockResolvedValueOnce(accepted(12, 5)).mockResolvedValueOnce(accepted(22, 6));
    const writer = playbackWriter(done, send, vi.fn());
    writer.mutate(sample(31));
    expect(send).not.toHaveBeenCalled();
    writer.begin();
    writer.mutate(sample(3));
    writer.mutate(sample(12));
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    writer.mutate(sample(22));
    expect(send).toHaveBeenNthCalledWith(1, expect.objectContaining({ intent: "replay", base_revision: 4 }));
    expect(send).toHaveBeenNthCalledWith(2, expect.objectContaining({ intent: "replay", base_revision: 4 }));
    expect(send).toHaveBeenNthCalledWith(3, expect.objectContaining({ intent: "progress", base_revision: 5 }));
  });
});
