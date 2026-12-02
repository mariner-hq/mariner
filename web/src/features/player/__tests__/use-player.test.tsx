import { act, fireEvent, waitFor } from "@testing-library/react";
import { useEffect, useRef } from "react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { describe, expect, it, vi, afterEach, beforeEach, type MockInstance } from "vitest";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { createClientMocksFromRef, createClientMockShape } from "@/test/mocks/client";
import { PlayerProvider } from "@/features/player/PlayerProvider";
import { strings } from "@/lib/strings";
import { usePlayer, usePlayerPosition, type PlayerContextValue, type PlayerPositionContextValue } from "@/features/player/hooks/use-player";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];
type PlaybackStateResponse = components["schemas"]["PlaybackStateResponse"];
type SubtitleResponse = components["schemas"]["SubtitleResponse"];

/** The mocked hls.js instance the provider creates — the test drives events
 *  through it (LEVELS_UPDATED, ERROR) and inspects level switching. */
interface MockHlsInstance {
  loadSource: ReturnType<typeof vi.fn>;
  attachMedia: ReturnType<typeof vi.fn>;
  destroy: ReturnType<typeof vi.fn>;
  startLoad: ReturnType<typeof vi.fn>;
  recoverMediaError: ReturnType<typeof vi.fn>;
  emit: (event: string, data?: unknown) => void;
  currentLevel: number;
  nextLevel: number;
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
    nextLevel = -1;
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
      if (event === "hlsLevelsUpdated") {
        // hls.js sets its `levels` array before emitting LEVELS_UPDATED —
        // mirror that so the height-based level resolution reads it.
        const levels = (data as { levels?: unknown[] } | undefined)?.levels;
        if (Array.isArray(levels)) this.levels = levels;
      }
      for (const listener of this.listeners[event] ?? []) listener(event, data);
    }
  }
  return { default: MockHls };
});

// The server transcodes lazily — the provider polls the master playlist into
// existence before loading it. Resolve immediately by default; individual
// tests override the mock to exercise the warm-up and timeout paths.
vi.mock("@/features/player/lib/hls-manifest", () => ({
  waitForManifestReady: vi.fn(async () => true),
}));

import { waitForManifestReady } from "@/features/player/lib/hls-manifest";
import { setPlaybackLaunch } from "@/features/player/lib/playback-launch";

/* ------------------------------------------------------------------ */
/*  Fixtures */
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
    needs_review: false,
    art_chain_resolved: false,
    cast: [],
    crew: [],
    trailers: [],
    companies: [],
    genres: [],
    season_id: null,
    episode_number: null,
    ...overrides,
  };
}

function mockHlsSession(overrides: Partial<components["schemas"]["HlsSessionResponse"]> = {}) {
  return {
    session_id: "sess-1",
    master_playlist_url: "/api/v1/hls/sess-1/master.m3u8",
    active_tiers: ["1080p", "720p"],
    duration_seconds: 2_590,
    start_seconds: 0,
    ...overrides,
  };
}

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
    servable: true,
    hearing_impaired: false,
    created_at: 1_700_000_000,
    updated_at: 1_700_000_000,
    track_index: 1,
    ...overrides,
  };
}

/* ------------------------------------------------------------------ */
/*  Harness: mirrors PlayerPage — opens the item on mount, leaves on */
/*  unmount, and exposes the context for assertions. The provider */
/*  renders the <video> element itself. */
/* ------------------------------------------------------------------ */

/** The full observable player state: the harness merges the stable context
 *  and the high-frequency telemetry context, so assertions read either shape
 *  (`state.position` and top-level `sessionStart` both resolve). */
type PlayerResult = Omit<PlayerContextValue, "state"> &
  PlayerPositionContextValue & {
    state: PlayerContextValue["state"] & PlayerPositionContextValue;
  };

function renderPlayer(itemId: string) {
  const resultRef: { current: PlayerResult | null } = { current: null };
  // Context-split proof: once `armed`, every render must hand out the exact
  // same main-context objects (state/actions) — the flag flips if a render
  // ever differs. Position ticks must not re-create them.
  const split = {
    armed: false,
    stable: true,
    state: null as PlayerContextValue["state"] | null,
    actions: null as PlayerContextValue["actions"] | null,
  };
  function Harness() {
    const player = usePlayer();
    const position = usePlayerPosition();
    resultRef.current = { ...player, ...position, state: { ...player.state, ...position } };
    if (split.armed) {
      if (split.state === null) {
        split.state = player.state;
        split.actions = player.actions;
      } else if (split.state !== player.state || split.actions !== player.actions) {
        split.stable = false;
      }
    }
    const actionsRef = useRef(player.actions);
    useEffect(() => {
      actionsRef.current = player.actions;
    });
    useEffect(() => {
      actionsRef.current.open(itemId);
      return () => actionsRef.current.leave();
      // itemId is fixed per harness render — the effect runs once on mount.
    }, []);
    return null;
  }
  // The provider needs a router context (it navigates for the mini-player);
  // mirror the real layout: provider above the page, inside the router.
  const rootRoute = createRootRoute({
    component: () => (
      <PlayerProvider>
        <Outlet />
      </PlayerProvider>
    ),
  });
  const harnessRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/",
    component: Harness,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([harnessRoute]),
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  const utils = renderWithProvider(<RouterProvider router={router} />);
  return { resultRef, split, unmount: utils.unmount };
}

function videoEl(): HTMLVideoElement {
  const video = document.querySelector<HTMLVideoElement>('[data-testid="player-video"]');
  if (!video) throw new Error("no player video element rendered");
  return video;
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
  api("items.technical_info.get").mockResolvedValue({
    data: {
      audio_tracks: [],
      subtitle_tracks: [],
      // jsdom's canPlayType always returns "" → not directly playable → the
      // player picks the HLS (transcode) path.
      summary: {
        container: "matroska,webm",
        video_codec: "h264",
        audio_codec: "aac",
        resolution_width: 1920,
        resolution_height: 1080,
        duration_seconds: 2_590,
        created_at: 0,
        updated_at: 0,
      },
    },
    error: undefined,
  });
  // The session response reports the EFFECTIVE anchor. A mid-file resume /
  // far seek is echoed back as-is (no clamp/backoff applies); tests that
  // exercise a backed-off near-end anchor override `start_seconds` on the
  // response explicitly.
  api("streaming.items.hls.get").mockImplementation(
    async (_itemId: string, params: { start_seconds?: number }) => ({
      data: mockHlsSession({ start_seconds: params?.start_seconds ?? 0 }),
      error: undefined,
    }),
  );
  api("streaming.hls.deleteById.delete").mockResolvedValue({ data: undefined, error: undefined });
  // The smooth-quality-switch wait polls the target tier's playlist and the
  // keepalive requests the master — a ready playlist by default so the wait
  // resolves immediately; individual tests override as needed.
  api("streaming.hls.path.get").mockResolvedValue({
    data: "#EXTM3U\n#EXTINF:6.0,\nsegment_000.ts\n#EXTINF:6.0,\nsegment_001.ts\n#EXTINF:6.0,\nsegment_002.ts\n#EXTINF:6.0,\nsegment_003.ts\n#EXTINF:6.0,\nsegment_004.ts",
    error: undefined,
    response: new Response(null, { status: 200 }),
  });
  // The custom subtitle layer fetches the selected track's WebVTT through
  // the generated client (parseAs text).
  api("subtitles.items.subtitles.getById.get").mockResolvedValue({
    data: "WEBVTT\n\n00:00:00.000 --> 00:00:10.000\nHello\n\n00:00:10.000 --> 00:00:20.000\nWorld",
    error: undefined,
  });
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
/*  Tests */
/* ------------------------------------------------------------------ */

describe("PlayerProvider", () => {
  let playSpy: MockInstance<() => Promise<void>>;

  beforeEach(() => {
    // restoreAllMocks undoes the canPlayType spies the direct-play tests
    // install (clearAllMocks only clears calls, not implementations).
    vi.restoreAllMocks();
    hlsMockRef.current = null;
    playSpy = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
    // The smooth-quality-switch wait polls the target tier's playlist (and
    // the keepalive HEADs the master) — a ready playlist by default so the
    // wait resolves immediately; individual tests override as needed.
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => ({
        ok: true,
        text: async () =>
          "#EXTM3U\n#EXTINF:6.0,\nsegment_000.ts\n#EXTINF:6.0,\nsegment_001.ts\n#EXTINF:6.0,\nsegment_002.ts\n#EXTINF:6.0,\nsegment_003.ts\n#EXTINF:6.0,\nsegment_004.ts\n",
      })),
    );
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("fetches item, HLS session, subtitles, trickplay, next-up and playback state on mount", async () => {
    const api = setupApi();
    api("subtitles.items.subtitles.get").mockResolvedValue({ data: [mockSubtitle()], error: undefined });
    api("playback.items.next_up.get").mockResolvedValue({
      data: mockItem({ id: "item-2", title: "Next Episode", season_id: "season-1", episode_number: 2 }),
      error: undefined,
    });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.item?.title).toBe("Test Movie"));

    expect(api("items.getById.get")).toHaveBeenCalledWith("item-1");
    // No saved position → the session starts from the beginning (after the
    // resume decision settles: the item and playback state both resolve).
    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 0 }),
      ),
    );
    expect(api("subtitles.items.subtitles.get")).toHaveBeenCalledWith("item-1");
    expect(api("items.trickplay.get")).toHaveBeenCalledWith("item-1");
    expect(api("playback.items.next_up.get")).toHaveBeenCalledWith("item-1");
    expect(api("playback.items.playback_state.get")).toHaveBeenCalledWith("item-1");
    expect(resultRef.current?.sessionStart).toBe(0);
    expect(resultRef.current?.subtitleTracks).toHaveLength(1);
    expect(resultRef.current?.trickplay).toBeNull();
    expect(resultRef.current?.nextUp?.id).toBe("item-2");
    // The seek-bar/timer total comes from the probed duration in the session
    // response — never the growing transcode window.
    expect(resultRef.current?.state.duration).toBe(2_590);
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
    // The lazy transcode playlist has no ENDLIST until the file is done;
    // anchoring to the window start avoids the live-edge skip (~3 segments).
    expect(hls?.config?.startPosition).toBe(0);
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
      expect(api("streaming.hls.deleteById.delete")).toHaveBeenCalledWith(
        "sess-1",
        expect.objectContaining({ client_session_id: expect.any(String) }),
        { keepalive: true },
      ),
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
      expect(api("streaming.hls.deleteById.delete")).toHaveBeenCalledWith(
        "sess-1",
        expect.objectContaining({ client_session_id: expect.any(String) }),
        { keepalive: true },
      ),
    );
  });

  it("probes canPlayType with a single codecs parameter (RFC 6381 hints)", async () => {
    const api = setupApi();
    const canPlay = vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    api("items.technical_info.get").mockResolvedValue({
      data: {
        audio_tracks: [],
        subtitle_tracks: [],
        summary: {
          container: "mov,mp4,m4a,3gp,3g2,mj2",
          video_codec: "h264",
          audio_codec: "aac",
          resolution_width: 1920,
          resolution_height: 1080,
          duration_seconds: 2_590,
          created_at: 0,
          updated_at: 0,
        },
      },
      error: undefined,
    });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.playback?.mode).toBe("direct"));

    // The probe must carry EXACTLY one codecs parameter — the old code baked
    // codecs into directPlayMime AND appended a second codecs= in the probe,
    // producing a malformed media type that Chrome's strict parser rejected
    // (the direct play never engaged; the test mock hid it).
    const probe = canPlay.mock.calls[0]?.[0];
    expect(probe).toBe('video/mp4; codecs="avc1.64001F, mp4a.40.2"');
    expect(probe.match(/codecs=/g)).toHaveLength(1);
  });

  it("direct-plays a compatible source without minting an HLS session", async () => {
    const api = setupApi();
    // The browser reports it can play mp4/h264/aac → direct play, no transcode.
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    api("items.technical_info.get").mockResolvedValue({
      data: {
        audio_tracks: [],
        subtitle_tracks: [],
        summary: {
          container: "mov,mp4,m4a,3gp,3g2,mj2",
          video_codec: "h264",
          audio_codec: "aac",
          resolution_width: 1920,
          resolution_height: 1080,
          duration_seconds: 2_590,
          created_at: 0,
          updated_at: 0,
        },
      },
      error: undefined,
    });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.playback?.mode).toBe("direct"));
    await waitFor(() => expect(videoEl().src).toContain("/api/v1/items/item-1/stream"));

    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
    // The element starts playing once its metadata is ready (canplay).
    fireEvent(videoEl(), new Event("canplay"));
    await waitFor(() => expect(playSpy).toHaveBeenCalled());
  });

  it("resumes in direct mode by seeking the element once metadata arrives", async () => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    api("items.technical_info.get").mockResolvedValue({
      data: {
        audio_tracks: [],
        subtitle_tracks: [],
        summary: {
          container: "mov,mp4,m4a,3gp,3g2,mj2",
          video_codec: "h264",
          audio_codec: "aac",
          resolution_width: 1920,
          resolution_height: 1080,
          duration_seconds: 2_590,
          created_at: 0,
          updated_at: 0,
        },
      },
      error: undefined,
    });
    api("playback.items.playback_state.get").mockResolvedValue({ data: mockPlaybackState, error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    // Direct play mints no session before the choice either.
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();

    act(() => {
      resultRef.current?.actions.resumeFromPosition(754);
    });
    await waitFor(() => expect(videoEl().src).toContain("/api/v1/items/item-1/stream"));

    // The position applies once the element can play (native seek).
    fireEvent(videoEl(), new Event("canplay"));
    expect(videoEl().currentTime).toBe(754);
    await waitFor(() => expect(playSpy).toHaveBeenCalled());
  });

  it("seeks natively in direct mode without re-minting", async () => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    api("items.technical_info.get").mockResolvedValue({
      data: {
        audio_tracks: [],
        subtitle_tracks: [],
        summary: {
          container: "mov,mp4,m4a,3gp,3g2,mj2",
          video_codec: "h264",
          audio_codec: "aac",
          resolution_width: 1920,
          resolution_height: 1080,
          duration_seconds: 2_590,
          created_at: 0,
          updated_at: 0,
        },
      },
      error: undefined,
    });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.playback?.mode).toBe("direct"));
    await waitFor(() => expect(videoEl().src).toContain("/stream"));

    setMediaState(120, 50);
    act(() => {
      resultRef.current?.actions.seek(90);
    });
    expect(videoEl().currentTime).toBe(90);
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
  });

  it("keeps content time in sync for a direct-play resume (no double offset)", async () => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    api("items.technical_info.get").mockResolvedValue({
      data: {
        audio_tracks: [],
        subtitle_tracks: [],
        summary: {
          container: "mov,mp4,m4a,3gp,3g2,mj2",
          video_codec: "h264",
          audio_codec: "aac",
          resolution_width: 1920,
          resolution_height: 1080,
          duration_seconds: 2_590,
          created_at: 0,
          updated_at: 0,
        },
      },
      error: undefined,
    });
    api("playback.items.playback_state.get").mockResolvedValue({ data: mockPlaybackState, error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    act(() => {
      resultRef.current?.actions.resumeFromPosition(754);
    });
    await waitFor(() => expect(videoEl().src).toContain("/stream"));
    fireEvent(videoEl(), new Event("canplay"));
    expect(videoEl().currentTime).toBe(754);

    // Direct play seeks natively — media time IS content time. Driving the
    // media to 800s must read as 800s (not 754+800) and the total must stay
    // the real 2,590s (not 2,590+754). The old code double-counted the
    // resume offset and inflated the duration.
    setMediaState(2_590, 800);
    await waitFor(() => expect(resultRef.current?.state.position).toBe(800));
    expect(resultRef.current?.state.duration).toBe(2_590);
    expect(resultRef.current?.sessionStart).toBe(0);
  });

  it("anchors a remux resume at the playhead and disables seeking until finalized (WI-5 v2)", async () => {
    const api = setupApi();
    // Engine: rejects the mkv container but accepts video/mp4 → remux mode.
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((probe) =>
      probe.startsWith("video/mp4") ? "maybe" : "",
    );
    // The finalize poll: first HEAD growing, then finalized.
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(new Response(null, { status: 200, headers: { "accept-ranges": "none" } }))
      .mockResolvedValue(new Response(null, { status: 200, headers: { "accept-ranges": "bytes" } }));
    vi.stubGlobal("fetch", fetchMock);
    api("items.technical_info.get").mockResolvedValue({
      data: {
        audio_tracks: [],
        subtitle_tracks: [],
        summary: {
          container: "matroska,webm",
          video_codec: "h264",
          audio_codec: "aac",
          resolution_width: 1920,
          resolution_height: 1080,
          duration_seconds: 2_590,
          created_at: 0,
          updated_at: 0,
        },
      },
      error: undefined,
    });
    api("playback.items.playback_state.get").mockResolvedValue({ data: mockPlaybackState, error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.playback?.mode).toBe("remux"));
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    act(() => {
      resultRef.current?.actions.resumeFromPosition(754);
    });
    await waitFor(() => expect(videoEl().src).toContain("start_seconds=754"));

    // Growing: the session window starts at the anchor, so media time is
    // offset by it — and the seek bar is inert until the file finalizes.
    expect(resultRef.current?.sessionStart).toBe(754);
    expect(resultRef.current?.seekingDisabled).toBe(true);
    setMediaState(2_590, 46); // media 46 = content 800
    await waitFor(() => expect(resultRef.current?.state.position).toBe(800));

    // The job finishes: the poll sees the finalized state, the src is
    // re-pointed at the finalized file, and seeking is re-enabled.
    await waitFor(() => expect(resultRef.current?.seekingDisabled).toBe(false), { timeout: 5_000 });
    await waitFor(() => expect(videoEl().src).toContain("final=1"));
    // The media position is restored through the pendingSeek machinery.
    fireEvent(videoEl(), new Event("canplay"));
    expect(videoEl().currentTime).toBe(46);
  });

  it("position ticks re-render only the telemetry context, not the chrome", async () => {
    setupApi();
    const { resultRef, split } = renderPlayer("item-1");
    await waitForHls(resultRef);

    // Settle every other state change first — buffering is the last thing
    // that can flip during attach, so the ticks below are pure position
    // updates.
    fireEvent(videoEl(), new Event("canplay"));
    await waitFor(() => expect(resultRef.current?.state.buffering).toBe(false));

    // Anchor the baseline on the first tick's render, then tick again: the
    // second tick must hand out the exact same main-context objects — only
    // usePlayerPosition() subscribers (seek bar, subtitle layer) re-render.
    split.armed = true;
    setMediaState(2_590, 500);
    await waitFor(() => expect(resultRef.current?.state.position).toBe(500));
    setMediaState(2_590, 600);
    await waitFor(() => expect(resultRef.current?.state.position).toBe(600));
    expect(split.stable).toBe(true);
  });

  it("does not re-mint the HLS session when the tab regains focus", async () => {
    const api = setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    expect(api("streaming.items.hls.get")).toHaveBeenCalledTimes(1);

    // Regaining focus used to refetch the stale session query (TanStack's
    // refetchOnWindowFocus default), minting a NEW session and re-attaching
    // the video at the session start — playback jumped back to the resume or
    // seek target after every tab switch.
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(api("streaming.items.hls.get")).toHaveBeenCalledTimes(1);
  });

  it("keeps Auto selected after the user picks it (ABR switches do not move the highlight)", async () => {
    setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);

    act(() => {
      resultRef.current?.actions.setQuality("auto");
    });
    expect(resultRef.current?.activeQuality).toBe("auto");

    // hls.js reports its first ABR pick (the bottom tier, typical for a
    // lazily-paced transcode) — the selector must stay on the user's Auto.
    act(() => {
      hlsMockRef.current?.emit("hlsLevelSwitched", { level: 0 });
    });
    expect(resultRef.current?.activeQuality).toBe("auto");

    // A manual pick pins the selector to the chosen tier instead.
    act(() => {
      resultRef.current?.actions.setQuality("1");
    });
    act(() => {
      hlsMockRef.current?.emit("hlsLevelSwitched", { level: 0 });
    });
    expect(resultRef.current?.activeQuality).toBe("1");
  });

  it("defaults the selector to Auto and keeps it there (hls.js events never move the highlight)", async () => {
    setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);

    // Auto is selected until the user picks a tier — the forced top tier at
    // start is a playback decision, not a selector state.
    expect(resultRef.current?.activeQuality).toBe("auto");

    act(() => {
      hlsMockRef.current?.emit("hlsLevelSwitched", { level: 0 });
    });
    expect(resultRef.current?.activeQuality).toBe("auto");

    // A manual pick pins the selector to the chosen tier instead.
    act(() => {
      resultRef.current?.actions.setQuality("1");
    });
    act(() => {
      hlsMockRef.current?.emit("hlsLevelSwitched", { level: 0 });
    });
    expect(resultRef.current?.activeQuality).toBe("1");
  });

  it("resumes from a continue-watching launch hint even when the state fetch misses", async () => {
    const api = setupApi();
    // The playback-state fetch disagrees (404 — a stale home list vs the row)
    // — the launch hint must still open the resume dialog at the right spot.
    api("playback.items.playback_state.get").mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "no row" },
    });
    setPlaybackLaunch("item-1", 754, 2_590);

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    expect(resultRef.current?.resumePosition).toBe(754);

    act(() => {
      resultRef.current?.actions.resumeFromPosition(754);
    });
    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 754 }),
      ),
    );
  });

  it("retries the session request when the transcode slot is busy", async () => {
    const api = setupApi();
    // A 503 means another session (usually our own just-ended one after a
    // quick back/forward) still holds the transcode slot — the player waits
    // it out instead of surfacing a failure overlay.
    api("streaming.items.hls.get")
      .mockResolvedValueOnce({ data: undefined, error: { code: "service_unavailable", message: "busy" } })
      .mockResolvedValueOnce({ data: mockHlsSession(), error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(api("streaming.items.hls.get")).toHaveBeenCalledTimes(2), { timeout: 6_000 });
    await waitForHls(resultRef);
    expect(resultRef.current?.hlsError).toBe(false);
  });

  it("offers to resume and mints the session at the saved position on choice", async () => {
    const api = setupApi();
    api("playback.items.playback_state.get").mockResolvedValue({ data: mockPlaybackState, error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    expect(resultRef.current?.shouldOfferResume).toBe(true);

    // Nothing is transcoded until the user decides — no session request.
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();

    act(() => {
      resultRef.current?.actions.resumeFromPosition(754);
    });

    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 754 }),
      ),
    );
    await waitForHls(resultRef);
    // The session window starts at the resume point; media time 0 = content 754.
    expect(resultRef.current?.sessionStart).toBe(754);
  });

  it("restart from the resume dialog starts a session at the beginning", async () => {
    const api = setupApi();
    api("playback.items.playback_state.get").mockResolvedValue({ data: mockPlaybackState, error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));

    act(() => {
      resultRef.current?.actions.resumeFromPosition(0);
    });

    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 0 }),
      ),
    );
    expect(resultRef.current?.state.resumeOpen).toBe(false);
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

  it("seeks within the transcoded window directly on the media element", async () => {
    setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);

    // Transcode window so far: [0, 120]; seek inside the buffered region →
    // plain media seek (only a target past the buffered edge re-anchors).
    setMediaState(120, 100);
    Object.defineProperty(videoEl(), "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 120,
      },
      configurable: true,
    });
    act(() => {
      resultRef.current?.actions.seek(50);
    });
    expect(videoEl().currentTime).toBe(50);
  });

  it("re-mints the session at the target for a far seek and ends the old session", async () => {
    const api = setupApi();
    // First call (start 0) returns sess-1; the far-seek re-mint returns a
    // fresh session starting at the target.
    api("streaming.items.hls.get")
      .mockResolvedValueOnce({ data: mockHlsSession(), error: undefined })
      .mockResolvedValueOnce({
        data: mockHlsSession({
          session_id: "sess-2",
          start_seconds: 2_000,
          master_playlist_url: "/api/v1/hls/sess-2/master.m3u8",
        }),
        error: undefined,
      });
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
      "item-1",
      expect.objectContaining({ start_seconds: 0 }),
    );

    setMediaState(120, 100); // window edge = 120s
    act(() => {
      resultRef.current?.actions.seek(2_000);
    });

    // A new session is minted at the target (the old one is deleted).
    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 2_000 }),
      ),
    );
    await waitFor(() =>
      expect(api("streaming.hls.deleteById.delete")).toHaveBeenCalledWith(
        "sess-1",
        expect.objectContaining({ client_session_id: expect.any(String) }),
        { keepalive: true },
      ),
    );
  });

  it("exposes quality tiers from the session's ladder before the manifest parses", async () => {
    setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.qualityLevels.length).toBeGreaterThan(0));

    expect(resultRef.current?.qualityLevels.map((q) => q.label)).toEqual(["Auto", "1080p", "720p"]);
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
    // The default starts at the TOP tier (the ladder lists highest-first, so
    // the top is index 0 — the old `length - 1` forced the bottom tier).
    expect(hlsMockRef.current?.currentLevel).toBe(0);

    act(() => {
      resultRef.current?.actions.setQuality("1");
    });
    // Manual switches wait for the target tier's segment (playlist poll) then
    // defer to the next fragment boundary (nextLevel) — the current quality
    // keeps playing until the new one is ready.
    await waitFor(() => expect(hlsMockRef.current?.nextLevel).toBe(1));

    act(() => {
      resultRef.current?.actions.setQuality("auto");
    });
    expect(hlsMockRef.current?.nextLevel).toBe(-1);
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

  it("falls back to HLS when direct play errors and the user retries", async () => {
    // Direct mode engages when the codec probe accepts the container — same
    // spy the other direct-play tests install.
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    const api = setupApi();
    const { resultRef } = renderPlayer("item-1");

    // Direct mode: no HLS session minted, the element points at the range
    // stream. (Asserting the src proves the direct branch engaged.)
    await waitFor(() => {
      expect(videoEl().getAttribute("src")).toBe("/api/v1/items/item-1/stream");
    });
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();

    // The range stream fails → the failure overlay with Retry.
    fireEvent(videoEl(), new Event("error"));
    await waitFor(() => expect(resultRef.current?.state.videoError).toBe(strings.player.streamError));

    // Retry in direct mode: there is no HLS session to re-mint, so the
    // player falls back to the transcode pipeline (the mode decision's own
    // fallback) and the attach effect re-runs on the fresh session.
    act(() => {
      resultRef.current?.actions.dismissError();
    });

    await waitFor(() => expect(api("streaming.items.hls.get")).toHaveBeenCalled());
    await waitForHls(resultRef);
    expect(resultRef.current?.state.videoError).toBeNull();
    expect(hlsMockRef.current?.loadSource).toHaveBeenCalled();
  });

  it("saves the position on the playing → paused transition in content time", async () => {
    const api = setupApi();
    api("playback.items.playback_state.get").mockResolvedValue({ data: mockPlaybackState, error: undefined });
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));

    act(() => {
      resultRef.current?.actions.resumeFromPosition(754);
    });
    await waitForHls(resultRef);

    // Media time 100 within a window that starts at 754 → content position 854.
    setMediaState(120, 100);
    fireEvent(videoEl(), new Event("play"));
    fireEvent(videoEl(), new Event("pause"));

    await waitFor(() => {
      expect(api("playback.items.playback_state.put")).toHaveBeenCalledWith("item-1", {
        position_seconds: 854,
        duration_seconds: 2_590,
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
      expect(api("playback.items.playback_state.put")).toHaveBeenCalledWith(
        "item-1",
        {
          position_seconds: 42,
          duration_seconds: 2_590,
        },
        { keepalive: true },
      );
    });
  });

  it("selects the default subtitle track and fetches its WebVTT for the layer", async () => {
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
    // Override the setupApi default so the layer's exact fetch is observable.
    const getById = api("subtitles.items.subtitles.getById.get");
    getById.mockClear();

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.subtitle).toBe("sub-default"));

    // The custom subtitle layer fetches the selected track's WebVTT through
    // the generated client.
    await waitFor(() =>
      expect(getById).toHaveBeenCalledWith("item-1", "sub-default", expect.objectContaining({ parseAs: "text" })),
    );

    // Forced tracks render even when subtitles are off — the layer keeps
    // fetching the forced track's VTT.
    act(() => {
      resultRef.current?.actions.setSubtitle(null);
    });
    await waitFor(() =>
      expect(getById).toHaveBeenCalledWith("item-1", "sub-forced", expect.objectContaining({ parseAs: "text" })),
    );
  });

  it("keeps subtitles off once the user turns them off", async () => {
    const api = setupApi();
    api("subtitles.items.subtitles.get").mockResolvedValue({
      data: [mockSubtitle({ id: "sub-default", is_default: true })],
      error: undefined,
    });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.subtitle).toBe("sub-default"));

    act(() => {
      resultRef.current?.actions.setSubtitle(null);
    });
    expect(resultRef.current?.state.subtitle).toBeNull();

    // The auto-select must not re-pick the default track after an explicit
    // "Off" — the toggle would otherwise flash back immediately.
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(resultRef.current?.state.subtitle).toBeNull();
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

  it("gates the readability scrim on the chrome, not on playback", async () => {
    setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.item).not.toBeNull());

    const scrim = () => {
      const el = document.querySelector('[data-testid="player-scrim"]');
      if (!el) throw new Error("no player scrim rendered");
      return el;
    };
    // Chrome is up before anything plays.
    expect(scrim().className).toContain("opacity-100");

    // Playing and undisturbed the chrome auto-hides, so the scrim must too.
    // The element's listeners are wired by the attach, so drive it after.
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
    fireEvent(videoEl(), new Event("play"));
    await waitFor(() => expect(resultRef.current?.state.playing).toBe(true));
    expect(scrim().className).toContain("opacity-0");

    // Interaction brings both back.
    const stage = document.querySelector('[data-testid="player-stage"]');
    if (!stage) throw new Error("no player stage rendered");
    fireEvent.mouseMove(stage);
    await waitFor(() => expect(scrim().className).toContain("opacity-100"));
  });

  /* ---- Profile preference wiring ---- */

  function seedPreferences(api: ReturnType<typeof setupApi>, preferences: unknown[]) {
    api("me.preferences.get").mockResolvedValue(apiOk({ preferences }));
  }

  it("seeds the initial volume from the profile preference", async () => {
    const api = setupApi();
    seedPreferences(api, [
      { key: "playback.default_volume", value: 25, source: "profile", kind: "percent", section: "playback" },
    ]);

    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    await waitFor(() => expect(resultRef.current?.state.volume).toBe(25));
  });

  it("writes the autoplay preference when the next-up switch changes", async () => {
    const api = setupApi();
    seedPreferences(api, [
      { key: "playback.autoplay_next", value: false, source: "profile", kind: "bool", section: "playback" },
    ]);
    const update = api("me.preferences.update.put").mockResolvedValue(
      apiOk({ key: "playback.autoplay_next", value: true, source: "profile", applied: true }),
    );

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.autoplayNext).toBe(false));

    act(() => {
      resultRef.current?.actions.setAutoplayNext(true);
    });
    await waitFor(() =>
      expect(update).toHaveBeenCalledWith("playback.autoplay_next", { value: true }),
    );
  });

  it("reads the next-episode wait preference into player state", async () => {
    const api = setupApi();
    seedPreferences(api, [
      { key: "playback.next_up_wait", value: 25, source: "profile", kind: "int", section: "playback", min: 0, max: 30 },
    ]);

    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    await waitFor(() => expect(resultRef.current?.state.nextUpWait).toBe(25));
  });

  it("resumes directly when resume_behaviour is 'resume'", async () => {
    const api = setupApi();
    seedPreferences(api, [
      { key: "playback.resume_behaviour", value: "resume", source: "profile", kind: "oneof", section: "playback" },
    ]);
    api("playback.items.playback_state.get").mockResolvedValue({ data: mockPlaybackState, error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 754 }),
      ),
    );
    expect(resultRef.current?.state.resumeOpen).toBe(false);
  });

  it("restarts when resume_behaviour is 'restart'", async () => {
    const api = setupApi();
    seedPreferences(api, [
      { key: "playback.resume_behaviour", value: "restart", source: "profile", kind: "oneof", section: "playback" },
    ]);
    api("playback.items.playback_state.get").mockResolvedValue({ data: mockPlaybackState, error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 0 }),
      ),
    );
    expect(resultRef.current?.state.resumeOpen).toBe(false);
  });
});
