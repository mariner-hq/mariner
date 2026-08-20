import { afterEach, describe, expect, it, vi } from "vitest";
// Imported BEFORE the module-under-test (which pulls in the mocked client) —
// vitest hoists vi.mock above imports, so the factory needs this binding
// initialized before the mock is first requested.
import { createClientMockShape } from "@/test/mocks/client";
import { waitForManifestReady } from "@/features/player/lib/hls-manifest";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

function pathMock() {
  const shape = clientRef.current;
  if (!shape) throw new Error("client mock not initialized");
  return vi.mocked(shape.streaming.hls.path.get);
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("waitForManifestReady", () => {
  it("returns true immediately when the playlist already exists", async () => {
    pathMock().mockResolvedValue({ data: "#EXTM3U", error: undefined, response: new Response(null, { status: 200 }) });
    await expect(waitForManifestReady("sess-1", "master.m3u8", { timeoutMs: 1_000, pollMs: 50 })).resolves.toBe(true);
    expect(pathMock()).toHaveBeenCalledTimes(1);
  });

  it("polls while the playlist 404s and resolves once it appears", async () => {
    vi.useFakeTimers();
    let calls = 0;
    pathMock().mockImplementation(async () => {
      calls += 1;
      return calls >= 3
        ? { data: "#EXTM3U", error: undefined, response: new Response(null, { status: 200 }) }
        : { data: undefined, error: { code: "not_found", message: "not ready" }, response: new Response(null, { status: 404 }) };
    });
    const promise = waitForManifestReady("sess-1", "master.m3u8", { timeoutMs: 1_000, pollMs: 50 });
    await vi.advanceTimersByTimeAsync(200);
    await expect(promise).resolves.toBe(true);
    expect(calls).toBe(3);
  });

  it("gives up when the playlist never appears before the deadline", async () => {
    vi.useFakeTimers();
    pathMock().mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "not ready" },
      response: new Response(null, { status: 404 }),
    });
    const promise = waitForManifestReady("sess-1", "master.m3u8", { timeoutMs: 120, pollMs: 50 });
    await vi.advanceTimersByTimeAsync(500);
    await expect(promise).resolves.toBe(false);
  });

  it("aborts early on an authentication failure instead of polling to the deadline", async () => {
    vi.useFakeTimers();
    pathMock().mockResolvedValue({
      data: undefined,
      error: { code: "unauthorized", message: "no session" },
      response: new Response(null, { status: 401 }),
    });
    const promise = waitForManifestReady("sess-1", "master.m3u8", { timeoutMs: 1_000, pollMs: 50 });
    await vi.advanceTimersByTimeAsync(0);
    await expect(promise).resolves.toBe(false);
    expect(pathMock()).toHaveBeenCalledTimes(1);
  });

  it("stops polling when aborted", async () => {
    vi.useFakeTimers();
    pathMock().mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "not ready" },
      response: new Response(null, { status: 404 }),
    });
    const abort = new AbortController();
    const promise = waitForManifestReady("sess-1", "master.m3u8", {
      timeoutMs: 10_000,
      pollMs: 50,
      signal: abort.signal,
    });
    abort.abort();
    await vi.advanceTimersByTimeAsync(0);
    await expect(promise).resolves.toBe(false);
  });
});
