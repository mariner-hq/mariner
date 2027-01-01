import { afterEach, describe, expect, it, vi } from "vitest";
// Imported before the module-under-test — vitest hoists vi.mock above imports,
// so the mock factory needs this binding initialized before it is requested.
import { createClientMockShape, type ApiMock } from "@/test/mocks/client";
import { waitForManifestReady } from "@/features/player/lib/hls-manifest";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

function pathMock(): ApiMock {
  const shape = clientRef.current;
  if (!shape) throw new Error("client mock not initialized");
  return shape.streaming.hls.path.get;
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("waitForManifestReady", () => {
  it("aborts an in-flight readiness request at the deadline", async () => {
    const aborted = vi.fn();
    pathMock().mockImplementationOnce((_id, _path, { signal }: { signal?: AbortSignal }) =>
      new Promise((_resolve, reject) => {
        signal?.addEventListener("abort", () => {
          aborted();
          reject(signal.reason);
        });
      }));
    const ready = waitForManifestReady("sess-1", "master.m3u8", { timeoutMs: 20 });
    await vi.waitFor(() => expect(aborted).toHaveBeenCalledOnce(), { timeout: 500 });
    await expect(ready).resolves.toBe(false);
  });

  it("returns true immediately when the playlist already exists", async () => {
    const onManifest = vi.fn();
    pathMock().mockResolvedValue({ data: "#EXTM3U", error: undefined, response: new Response(null, { status: 200 }) });
    await expect(waitForManifestReady("sess-1", "master.m3u8", { timeoutMs: 1_000, pollMs: 50, onManifest })).resolves.toBe(true);
    expect(onManifest).toHaveBeenCalledWith("#EXTM3U");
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

  it("polls every 250 ms by default so a late master playlist is picked up promptly", async () => {
    vi.useFakeTimers();
    pathMock().mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "not ready" },
      response: new Response(null, { status: 404 }),
    });
    const promise = waitForManifestReady("sess-1", "master.m3u8", { timeoutMs: 1_000 });
    await vi.advanceTimersByTimeAsync(1_000);
    await expect(promise).resolves.toBe(false);
    // Polls at 0, 250, 500, 750 and 1000 ms.
    expect(pathMock()).toHaveBeenCalledTimes(5);
  });

  it("keeps polling until the 120 s default deadline", async () => {
    vi.useFakeTimers();
    pathMock().mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "not ready" },
      response: new Response(null, { status: 404 }),
    });
    const promise = waitForManifestReady("sess-1", "master.m3u8", { pollMs: 10_000 });
    await vi.advanceTimersByTimeAsync(119_999);
    // Polls at 0 through 110 s; the one at 120 s lands on the deadline.
    expect(pathMock()).toHaveBeenCalledTimes(12);
    await vi.advanceTimersByTimeAsync(1);
    await expect(promise).resolves.toBe(false);
    expect(pathMock()).toHaveBeenCalledTimes(13);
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
