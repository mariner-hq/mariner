import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi, beforeEach, type MockInstance } from "vitest";
import { renderWithProvider } from "@/test/render-page";
import { createClientMocksFromRef, createClientMockShape } from "@/test/mocks/client";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];
type PlaybackStateResponse = components["schemas"]["PlaybackStateResponse"];
type SubtitleResponse = components["schemas"]["SubtitleResponse"];

/** The mocked hls.js instance the hook creates — the test drives events
 *  through it (LEVELS_UPDATED, ERROR) and inspects level switching. */
interface MockHlsInstance {
  loadSource: ReturnType<typeof vi.fn>;
  attachMedia: ReturnType<typeof vi.fn>;
  destroy: ReturnType<typeof vi.fn>;
  startLoad: ReturnType<typeof vi.fn>;
  recoverMediaError: ReturnType<typeof vi.fn>;
  emit: (event: string, data?: unknown) => void;
  currentLevel: number;
  config: Record<string, unknown> | undefined;
}

const { clientRef } = vi.hoisted(() => ({ clientRef: { current: null as ReturnType<typeof createClientMockShape> | null } }));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const { hlsMockRef } = vi.hoisted(() => ({ hlsMockRef: { current: null as MockHlsInstance | null } }));

vi.mock("hls.js", () => {
  class MockHls {
    static isSupported = vi.fn(() => true);
    static Events = {
      LEVELS_UPDATED: "hlsLevelsUpdated",
      LEVEL_SWITCHED: "hlsLevelSwitched",
      ERROR: "hlsError",
    };
    static ErrorTypes = {
      NETWORK_ERROR: "networkError",
      MEDIA_ERROR: "mediaError",
      OTHER_ERROR: "otherError",
    };
    static ErrorDetails = {};
    config: Record<string, unknown> | undefined;
    levels: unknown[] = [];
    audioTracks: unknown[] = [];
    currentLevel = -1;
    loadSource = vi.fn();
    attachMedia = vi.fn();
    destroy = vi.fn();
    startLoad = vi.fn();
    recoverMediaError = vi.fn();
    private listeners: Record<string, Array<(...args: unknown[]) => void>> = {};
    on = vi.fn((event: string, listener: (...args: unknown[]) => void) => {
      (this.listeners[event] ??= []).push(listener);
    });
    off = vi.fn((event: string) => {
      delete this.listeners[event];
    });
    constructor(config?: Record<string, unknown>) {
      this.config = config;
      hlsMockRef.current = this;
    }
    emit(event: string, data?: unknown) {
      for (const listener of this.listeners[event] ?? []) listener(event, data);
    }
  }
  return { default: MockHls };
});

// The server transcodes lazily — the hook polls the master playlist into
// existence before loading it. Resolve immediately by default; individual
// tests override the mock to exercise the warm-up and timeout paths.
vi.mock("@/lib/hls-manifest", () => ({
  waitForManifestReady: vi.fn(async () => true),
}));

import { usePlayer } from "@/hooks/use-player";
import { waitForManifestReady } from "@/lib/hls-manifest";

/* ------------------------------------------------------------------ */
/*  Fixtures                                                           */
/* ------------------------------------------------------------------ */

function mockItem(overrides: Partial<ItemResponse> = {}): ItemResponse {
  return {
    id: "item-1",
    library_id: "lib-1",
    path: "/media/movies/movie.mkv",
    size: 1_000,
    mtime: 1_700_000_000,
    created_at: 1_700_000_000,
    updated_at: 1_700_000_000,
    title: "Test Movie",
    favorited: false,
    has_overrides: false,
    cast: [],
    crew: [],
    genres: [],
    season_id: null,
    episode_number: null,
    ...overrides,
  };
}

const mockHlsSession = {
  session_id: "sess-1",
  master_playlist_url: "/api/v1/hls/sess-1/master.m3u8",
  active_tiers: ["1080p", "720p"],
};

const mockPlaybackState: PlaybackStateResponse = {
  media_item_id: "item-1",
  position_seconds: 754,
  duration_seconds: 2_590,
  completed: false,
  updated_at: 1_700_000_000,
};

function mockSubtitle(overrides: Partial<SubtitleResponse> = {}): SubtitleResponse {
  return {
    id: "sub-1",
    media_item_id: "item-1",
    language: "en",
    format: "vtt",
    source: "embedded",
    forced: false,
    is_default: true,
    created_at: 1_700_000_000,
    updated_at: 1_700_000_000,
    track_index: 1,
    ...overrides,
  };
}

/* ------------------------------------------------------------------ */
/*  Harness: the hook needs a real <video> element in the DOM          */
/* ------------------------------------------------------------------ */

type PlayerResult = ReturnType<typeof usePlayer>;

function renderPlayer(itemId: string) {
  const resultRef: { current: PlayerResult | null } = { current: null };
  function Harness() {
    const player = usePlayer(itemId);
    resultRef.current = player;
    return <video ref={player.videoRef} data-testid="player-video" />;
  }
  const utils = renderWithProvider(<Harness />);
  return { resultRef, unmount: utils.unmount };
}

function videoEl(): HTMLVideoElement {
  return screen.getByTestId("player-video");
}

/** Drive the video into a known media state (duration + currentTime). */
function setMediaState(duration: number, currentTime: number) {
  const video = videoEl();
  Object.defineProperty(video, "duration", { value: duration, configurable: true });
  video.currentTime = currentTime;
  fireEvent(video, new Event("durationchange"));
  fireEvent(video, new Event("timeupdate"));
}

function setupApi() {
  const api = createClientMocksFromRef(clientRef);
  api("items.getById.get").mockResolvedValue({ data: mockItem(), error: undefined });
  api("streaming.items.hls.get").mockResolvedValue({ data: mockHlsSession, error: undefined });
  api("streaming.hls.deleteById.delete").mockResolvedValue({ data: undefined, error: undefined });
  api("subtitles.items.subtitles.get").mockResolvedValue({ data: [], error: undefined });
  api("items.trickplay.get").mockResolvedValue({ data: undefined, error: { code: "not_found", message: "no trickplay" } });
  api("playback.items.next_up.get").mockResolvedValue({ data: undefined, error: undefined });
  api("playback.items.playback_state.get").mockResolvedValue({ data: undefined, error: { code: "not_found", message: "no row" } });
  api("playback.items.playback_state.put").mockResolvedValue({ data: undefined, error: undefined });
  return api;
}

/** Wait until the player has an HLS session attached. */
async function waitForHls(resultRef: { current: PlayerResult | null }) {
  await waitFor(() => expect(resultRef.current?.state.isHlsReady).toBe(true));
  await waitFor(() => expect(hlsMockRef.current).not.toBeNull());
}

/* ------------------------------------------------------------------ */
/*  Tests                                                              */
/* ------------------------------------------------------------------ */

describe("usePlayer", () => {
  let playSpy: MockInstance<() => Promise<void>>;

  beforeEach(() => {
    vi.clearAllMocks();
    hlsMockRef.current = null;
    playSpy = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
  });

  it("fetches item, HLS session, subtitles, trickplay, next-up and playback state on mount", async () => {
    const api = setupApi();
    api("subtitles.items.subtitles.get").mockResolvedValue({ data: [mockSubtitle()], error: undefined });
    api("playback.items.next_up.get").mockResolvedValue({
      data: mockItem({ id: "item-2", title: "Next Episode", season_id: "season-1", episode_number: 2 }),
      error: undefined,
    });
    api("playback.items.playback_state.get").mockResolvedValue({ data: mockPlaybackState, error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.item?.title).toBe("Test Movie"));

    expect(api("items.getById.get")).toHaveBeenCalledWith("item-1");
    expect(api("streaming.items.hls.get")).toHaveBeenCalledWith("item-1");
    expect(api("subtitles.items.subtitles.get")).toHaveBeenCalledWith("item-1");
    expect(api("items.trickplay.get")).toHaveBeenCalledWith("item-1");
    expect(api("playback.items.next_up.get")).toHaveBeenCalledWith("item-1");
    expect(api("playback.items.playback_state.get")).toHaveBeenCalledWith("item-1");
    expect(resultRef.current?.hlsUrl).toBe("/api/v1/hls/sess-1/master.m3u8");
    expect(resultRef.current?.subtitleTracks).toHaveLength(1);
    expect(resultRef.current?.trickplay).toBeNull();
    expect(resultRef.current?.nextUp?.id).toBe("item-2");
  });

  it("does not fetch anything when the item id is empty", () => {
    const api = setupApi();
    renderPlayer("");
    expect(api("items.getById.get")).not.toHaveBeenCalled();
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
  });

  it("creates an HLS instance and attaches the master playlist to the video", async () => {
    setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);

    const hls = hlsMockRef.current;
    expect(hls?.loadSource).toHaveBeenCalledWith("/api/v1/hls/sess-1/master.m3u8");
    expect(hls?.attachMedia).toHaveBeenCalledWith(videoEl());
    // The manifest retry config covers transient failures after the
    // warm-up poll handed a ready playlist to hls.js.
    expect(hls?.config?.manifestLoadingMaxRetry).toBe(8);
  });

  it("waits for the master playlist before handing the URL to hls.js", async () => {
    setupApi();
    let resolveReady!: (ready: boolean) => void;
    vi.mocked(waitForManifestReady).mockReturnValueOnce(
      new Promise<boolean>((resolve) => {
        resolveReady = resolve;
      }),
    );

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.preparingStream).toBe(true));
    // No hls.js instance until the server says the playlist exists.
    expect(hlsMockRef.current).toBeNull();

    await act(async () => {
      resolveReady(true);
    });
    await waitForHls(resultRef);
    expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/sess-1/master.m3u8");
    expect(resultRef.current?.state.preparingStream).toBe(false);
  });

  it("surfaces a timeout error when the master playlist never appears", async () => {
    setupApi();
    vi.mocked(waitForManifestReady).mockResolvedValueOnce(false);

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() =>
      expect(resultRef.current?.state.videoError).toBe(strings.player.streamTimeout),
    );
    expect(resultRef.current?.state.buffering).toBe(false);
    expect(resultRef.current?.state.preparingStream).toBe(false);
    expect(hlsMockRef.current).toBeNull();
  });

  it("ends the server-side HLS session when the player unmounts", async () => {
    const api = setupApi();
    const { resultRef, unmount } = renderPlayer("item-1");
    await waitForHls(resultRef);

    unmount();

    await waitFor(() =>
      expect(api("streaming.hls.deleteById.delete")).toHaveBeenCalledWith("sess-1", {
        keepalive: true,
      }),
    );
  });

  it("ends the server-side HLS session on pagehide (refresh / tab close)", async () => {
    const api = setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);

    // React cleanup does not run when the document is torn down — the
    // pagehide listener covers refresh and tab close.
    fireEvent(window, new Event("pagehide"));

    await waitFor(() =>
      expect(api("streaming.hls.deleteById.delete")).toHaveBeenCalledWith("sess-1", {
        keepalive: true,
      }),
    );
  });

  it("offers to resume from a saved in-progress position and parks the video there", async () => {
    const api = setupApi();
    api("playback.items.playback_state.get").mockResolvedValue({ data: mockPlaybackState, error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    expect(resultRef.current?.shouldOfferResume).toBe(true);

    // The video is parked at the resume frame behind the dialog once ready.
    fireEvent(videoEl(), new Event("canplay"));
    expect(videoEl().currentTime).toBe(754);
  });

  it("does not offer resume for completed or zero positions, and starts playback", async () => {
    const api = setupApi();
    api("playback.items.playback_state.get").mockResolvedValue({
      data: { ...mockPlaybackState, completed: true },
      error: undefined,
    });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.shouldOfferResume).toBe(false));
    expect(resultRef.current?.state.resumeOpen).toBe(false);
    await waitFor(() => expect(playSpy).toHaveBeenCalled());
  });

  it("auto-plays from the start when no saved position exists", async () => {
    setupApi(); // default: playback-state 404 → null
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.isHlsReady).toBe(true));

    expect(resultRef.current?.shouldOfferResume).toBe(false);
    await waitFor(() => expect(playSpy).toHaveBeenCalled());
  });

  it("exposes quality tiers from the parsed HLS renditions and switches levels", async () => {
    setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);

    act(() => {
      hlsMockRef.current?.emit("hlsLevelsUpdated", {
        levels: [
          { height: 1080, bitrate: 5_000_000, name: "" },
          { height: 720, bitrate: 2_800_000, name: "" },
        ],
      });
    });

    expect(resultRef.current?.qualityLevels.map((q) => q.label)).toEqual(["Auto", "1080p", "720p"]);

    act(() => {
      resultRef.current?.actions.setQuality("1");
    });
    expect(hlsMockRef.current?.currentLevel).toBe(1);

    act(() => {
      resultRef.current?.actions.setQuality("auto");
    });
    expect(hlsMockRef.current?.currentLevel).toBe(-1);
  });

  it("recovers from fatal errors twice, then surfaces the failure", async () => {
    setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);

    const fatal = () =>
      act(() => {
        hlsMockRef.current?.emit("hlsError", { type: "networkError", fatal: true });
      });

    fatal();
    fatal();
    expect(resultRef.current?.state.videoError).toBeNull();

    fatal();
    expect(resultRef.current?.state.videoError).toBe(strings.player.streamError);

    act(() => {
      resultRef.current?.actions.dismissError();
    });
    expect(resultRef.current?.state.videoError).toBeNull();
    expect(resultRef.current?.state.buffering).toBe(true);
  });

  it("saves the position on the playing → paused transition", async () => {
    const api = setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);

    setMediaState(120, 100);
    fireEvent(videoEl(), new Event("play"));
    fireEvent(videoEl(), new Event("pause"));

    await waitFor(() => {
      expect(api("playback.items.playback_state.put")).toHaveBeenCalledWith("item-1", {
        position_seconds: 100,
        duration_seconds: 120,
      });
    });
    expect(resultRef.current?.state.playing).toBe(false);
  });

  it("saves the position on unmount", async () => {
    const api = setupApi();
    const { resultRef, unmount } = renderPlayer("item-1");
    await waitForHls(resultRef);

    setMediaState(120, 42);
    unmount();

    await waitFor(() => {
      expect(api("playback.items.playback_state.put")).toHaveBeenCalledWith("item-1", {
        position_seconds: 42,
        duration_seconds: 120,
      });
    });
  });

  it("selects the default subtitle track and wires only servable <track> elements", async () => {
    const api = setupApi();
    api("subtitles.items.subtitles.get").mockResolvedValue({
      data: [
        mockSubtitle({ id: "sub-default", is_default: true }),
        // Image-based subtitles can't be served as WebVTT — skipped entirely.
        mockSubtitle({ id: "sub-pgs", format: "hdmv_pgs_subtitle", is_default: false }),
        mockSubtitle({ id: "sub-forced", language: "fr", forced: true, is_default: false }),
      ],
      error: undefined,
    });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.subtitle).toBe("sub-default"));

    const tracks = Array.from(videoEl().querySelectorAll("track"));
    expect(tracks.map((track) => track.dataset.trackId)).toEqual(["sub-default", "sub-forced"]);

    // A forced track stays visible while subtitles are off.
    act(() => {
      resultRef.current?.actions.setSubtitle(null);
    });
    expect(tracks[1].dataset.trackId).toBe("sub-forced");
    expect(videoEl().querySelector('track[data-track-id="sub-forced"]')?.getAttribute("data-forced")).toBe("1");
  });

  it("keeps action callbacks referentially stable across re-renders", async () => {
    setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.item).not.toBeNull());

    const first = resultRef.current?.actions;
    setMediaState(120, 5);
    fireEvent(videoEl(), new Event("timeupdate"));

    // Only actions with no changing dependencies stay referentially stable.
    expect(resultRef.current?.actions.togglePlay).toBe(first?.togglePlay);
    expect(resultRef.current?.actions.openSettings).toBe(first?.openSettings);
    expect(resultRef.current?.actions.toggleMute).toBe(first?.toggleMute);
  });
});
