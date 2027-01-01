import Hls, { LoaderContextType } from "hls.js";
import { describe, expect, it, vi } from "vitest";
import { readyPlaylistLoader } from "@/features/player/lib/ready-playlist-loader";

const config = {
  loadPolicy: Hls.DefaultConfig.manifestLoadPolicy.default,
  maxRetry: 0, timeout: 1000, retryDelay: 0, maxRetryDelay: 0,
};
const url = new URL("/api/v1/hls/s1/master.m3u8", document.baseURI).href;
const master = { url, type: LoaderContextType.MANIFEST, responseType: "text" };

describe("ready playlist loader", () => {
  it.each([url, new URL(url).pathname])("reuses the readiness body once for %s and delegates other requests", async (source) => {
    const Base = Hls.DefaultConfig.loader;
    const load = vi.spyOn(Base.prototype, "load").mockImplementation(() => {});
    try {
      const Loader = readyPlaylistLoader(Base, url, "#EXTM3U", new AbortController().signal);
      const callbacks = { onSuccess: vi.fn(), onError: vi.fn(), onTimeout: vi.fn() };
      new Loader(Hls.DefaultConfig).load({ ...master, url: `${url}?other` }, config, callbacks);
      const request = { ...master, url: source };
      new Loader(Hls.DefaultConfig).load(request, config, callbacks);
      await Promise.resolve();
      expect(callbacks.onSuccess).toHaveBeenCalledWith(
        { url, data: "#EXTM3U", code: 200 }, expect.anything(), request, null,
      );
      new Loader(Hls.DefaultConfig).load(master, config, callbacks);
      expect(load).toHaveBeenCalledTimes(2);
    } finally {
      load.mockRestore();
    }
  });

  it("does not deliver the master after a session change", async () => {
    const controller = new AbortController();
    const Loader = readyPlaylistLoader(Hls.DefaultConfig.loader, url, "#EXTM3U", controller.signal);
    const callbacks = { onSuccess: vi.fn(), onError: vi.fn(), onTimeout: vi.fn() };
    new Loader(Hls.DefaultConfig).load(master, config, callbacks);
    controller.abort();
    await Promise.resolve();
    expect(callbacks.onSuccess).not.toHaveBeenCalled();
  });
});
