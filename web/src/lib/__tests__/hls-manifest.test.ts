import { afterEach, describe, expect, it, vi } from "vitest";
import { waitForManifestReady } from "@/lib/hls-manifest";

const ok = (status: number) => new Response(null, { status });

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("waitForManifestReady", () => {
  it("returns true immediately when the playlist already exists", async () => {
    const fetchMock = vi.fn(async () => ok(200));
    vi.stubGlobal("fetch", fetchMock);
    await expect(
      waitForManifestReady("/master.m3u8", { timeoutMs: 1_000, pollMs: 50 }),
    ).resolves.toBe(true);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("polls while the playlist 404s and resolves once it appears", async () => {
    vi.useFakeTimers();
    let calls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        calls += 1;
        return ok(calls >= 3 ? 200 : 404);
      }),
    );
    const promise = waitForManifestReady("/master.m3u8", { timeoutMs: 1_000, pollMs: 50 });
    await vi.advanceTimersByTimeAsync(200);
    await expect(promise).resolves.toBe(true);
    expect(calls).toBe(3);
  });

  it("gives up when the playlist never appears before the deadline", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("fetch", vi.fn(async () => ok(404)));
    const promise = waitForManifestReady("/master.m3u8", { timeoutMs: 120, pollMs: 50 });
    await vi.advanceTimersByTimeAsync(500);
    await expect(promise).resolves.toBe(false);
  });

  it("aborts early on 401/403 instead of polling to the deadline", async () => {
    vi.useFakeTimers();
    const fetchMock = vi.fn(async () => ok(401));
    vi.stubGlobal("fetch", fetchMock);
    const promise = waitForManifestReady("/master.m3u8", { timeoutMs: 1_000, pollMs: 50 });
    await vi.advanceTimersByTimeAsync(0);
    await expect(promise).resolves.toBe(false);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("stops polling when aborted", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("fetch", vi.fn(async () => ok(404)));
    const abort = new AbortController();
    const promise = waitForManifestReady("/master.m3u8", {
      timeoutMs: 10_000,
      pollMs: 50,
      signal: abort.signal,
    });
    abort.abort();
    await vi.advanceTimersByTimeAsync(0);
    await expect(promise).resolves.toBe(false);
  });
});
