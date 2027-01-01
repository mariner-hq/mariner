import { SourceTransition } from "@/features/player/lib/source-transition";
import { act, renderHook, waitFor } from "@testing-library/react";
import Hls, { LoaderContextType } from "hls.js";
import { afterEach, expect, it, vi } from "vitest";
import { createClientMockShape } from "@/test/mocks/client";
import { usePlaybackAttach } from "@/features/player/hooks/use-playback-attach";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

const playlist = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=600000,RESOLUTION=640x360\nsource/playlist.m3u8\n";

function attach() {
  // jsdom has no MediaSource. Keep the actual HLS parser, URL resolution,
  // readiness client and loader selection; stop at the rendition request.
  vi.spyOn(Hls, "isSupported").mockReturnValue(true);
  vi.spyOn(Hls.prototype, "attachMedia").mockImplementation(() => {});
  const load = vi.spyOn(Hls.DefaultConfig.loader.prototype, "load").mockImplementation(() => {});
  const video = document.createElement("video");
  vi.spyOn(video, "load").mockImplementation(() => {});
  const params: Parameters<typeof usePlaybackAttach>[0] = {
    playbackSync: true, activeItemId: "item", mode: "hls", positionRef: { current: 0 }, startSeconds: 0, windowStartSeconds: 0,
    hlsUrl: "/api/v1/hls/s1/master.m3u8", sessionId: "s1", summary: null, tiers: undefined,
    videoRef: { current: video }, hlsRef: { current: null }, manualLevelRef: { current: null },
    recoveriesRef: { current: 0 }, source: new SourceTransition(), remuxFinalizeTick: 0,
    remuxFinalizedRef: { current: false }, setStartSeconds: vi.fn(), dispatch: vi.fn(),
    setQualityLevels: vi.fn(), setQualityControllable: vi.fn(),
  };
  const { unmount } = renderHook(() => usePlaybackAttach(params));
  return { load, unmount };
}

it("uses the readiness GET as the only master request before loading a relative rendition", async () => {
  const get = clientRef.current?.streaming.hls.path.get;
  get?.mockResolvedValue({ data: playlist, response: new Response(playlist) });
  const { load, unmount } = attach();
  try {
    await waitFor(() => expect(load).toHaveBeenCalledOnce());
    expect(get).toHaveBeenCalledOnce();
    expect(load.mock.calls[0][0]).toMatchObject({
      type: LoaderContextType.LEVEL,
      url: new URL("/api/v1/hls/s1/source/playlist.m3u8", document.baseURI).href,
    });
  } finally {
    unmount();
  }
});

it("observes a rejected HLS import even if disposed during readiness", async () => {
  const failed = vi.fn(() => { throw new Error("chunk unavailable"); });
  vi.doMock("hls.js", failed);
  const get = clientRef.current?.streaming.hls.path.get;
  get?.mockImplementationOnce(() => new Promise(() => {}));
  const { load, unmount } = attach();
  try {
    await waitFor(() => expect(failed).toHaveBeenCalledOnce());
    expect(load).not.toHaveBeenCalled();
  } finally {
    unmount();
    vi.doUnmock("hls.js");
  }
});

it("discards a late readiness response after the attachment is removed", async () => {
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  const get = clientRef.current?.streaming.hls.path.get;
  get?.mockImplementationOnce(async () => {
    await held;
    return { data: playlist, response: new Response(playlist) };
  });
  const { load, unmount } = attach();
  expect(get).toHaveBeenCalledOnce();
  unmount();
  await act(async () => { release(); await held; });
  expect(load).not.toHaveBeenCalled();
  expect(Hls.prototype.attachMedia).not.toHaveBeenCalled();
});
