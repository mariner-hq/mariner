import { snapshot } from "./playback-snapshot";
import * as directPlay from "@/features/player/lib/direct-play";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { onlineManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { authSession } from "@/test/mocks/auth";
import { authKeys } from "@/lib/query-keys";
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
import { authGuardRoute, rootRoute } from "@/routes/layout.routes";
import { playerRoute } from "@/routes/player.routes";
import { ThemeProvider } from "@/features/theming/ThemeProvider";
import { ToastProvider } from "@/components/ui/Toast";
import { PlayerProvider } from "@/features/player/PlayerProvider";
import { strings } from "@/lib/strings";
import { usePlayer, usePlayerPosition, type PlayerContextValue, type PlayerPositionContextValue } from "@/features/player/hooks/use-player";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];
type PlaybackStateResponse = components["schemas"]["PlaybackStateResponse"];
type SubtitleResponse = components["schemas"]["SubtitleResponse"];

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
// existence before loading it. Immediate by default; tests override per case.
vi.mock("@/features/player/lib/hls-manifest", () => ({
  waitForManifestReady: vi.fn(async () => true),
}));

import { waitForManifestReady } from "@/features/player/lib/hls-manifest";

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
    burnable: false,
    hearing_impaired: false,
    created_at: 1_700_000_000,
    updated_at: 1_700_000_000,
    track_index: 1,
    ...overrides,
  };
}

/** The full observable player state: the stable context and the telemetry context
 *  merged, so assertions can read either shape. */
type PlayerResult = Omit<PlayerContextValue, "state"> &
  PlayerPositionContextValue & {
    state: PlayerContextValue["state"] & PlayerPositionContextValue;
  };

function renderPlayer(itemId: string, viewerId = "viewer") {
  const resultRef: { current: PlayerResult | null } = { current: null };
  // Context-split proof: once `armed`, every render must hand out the same
  // main-context objects (state/actions); position ticks must not re-create them.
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
    }, []);
    return null;
  }
  // The provider needs a router context (it navigates for the mini-player),
  // mirroring the real layout: provider above the page, inside the router.
  const rootRoute = createRootRoute({
    component: () => (
      <PlayerProvider key={viewerId} viewerId={viewerId}>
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
  const utils = renderWithProvider(<ToastProvider><RouterProvider router={router} /></ToastProvider>);
  return { resultRef, split, unmount: utils.unmount };
}

function videoEl(): HTMLVideoElement {
  const video = document.querySelector<HTMLVideoElement>('[data-testid="player-video"]');
  if (!video) throw new Error("no player video element rendered");
  return video;
}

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
      probe_state: "ok",
      probe_attempts: 0,
      audio_tracks: [],
      subtitle_tracks: [],
      // jsdom's canPlayType always returns "" → not directly playable, so the
      // player picks HLS.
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
  // The session response reports the EFFECTIVE anchor (a mid-file resume or far
  // seek echoes back as-is); tests exercising a backed-off near-end anchor
  // override `start_seconds` explicitly.
  api("streaming.items.hls.get").mockImplementation(
    async (_itemId: string, params: { start_seconds?: number }) => ({
      data: mockHlsSession({ start_seconds: params?.start_seconds ?? 0 }),
      error: undefined,
    }),
  );
  api("streaming.hls.deleteById.delete").mockResolvedValue({ data: undefined, error: undefined });
  // The smooth-quality-switch wait polls the target tier's playlist and the
  // keepalive requests the master — ready by default.
  api("streaming.hls.path.get").mockResolvedValue({
    data: "#EXTM3U\n#EXTINF:6.0,\nsegment_000.ts\n#EXTINF:6.0,\nsegment_001.ts\n#EXTINF:6.0,\nsegment_002.ts\n#EXTINF:6.0,\nsegment_003.ts\n#EXTINF:6.0,\nsegment_004.ts",
    error: undefined,
    response: new Response(null, { status: 200 }),
  });
  // The custom subtitle layer fetches the selected track's WebVTT as text.
  api("subtitles.items.subtitles.getById.get").mockResolvedValue({
    data: "WEBVTT\n\n00:00:00.000 --> 00:00:10.000\nHello\n\n00:00:10.000 --> 00:00:20.000\nWorld",
    error: undefined,
  });
  api("subtitles.items.subtitles.get").mockResolvedValue({ data: [], error: undefined });
  api("items.trickplay.get").mockResolvedValue({ data: undefined, error: { code: "not_found", message: "no trickplay" } });
  api("playback.items.next_up.get").mockResolvedValue({ response: new Response(null, { status: 204 }) });
  api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot() });
  api("playback.items.playback_sync.put").mockResolvedValue({ data: undefined, error: undefined });
  return api;
}

async function waitForHls(resultRef: { current: PlayerResult | null }) {
  await waitFor(() => expect(resultRef.current?.state.isHlsReady).toBe(true));
  await waitFor(() => expect(hlsMockRef.current).not.toBeNull());
}

describe("PlayerProvider", () => {
  let playSpy: MockInstance<() => Promise<void>>;

  beforeEach(() => {
    // restoreAllMocks undoes the canPlayType spies; Vitest 4 no longer resets
    // vi.fn() mocks there, so reset them explicitly as well.
    vi.restoreAllMocks();
    vi.resetAllMocks();
    hlsMockRef.current = null;
    playSpy = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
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

  it("discovers playback before engine attachment, keeps the stage through session recovery and tears down on 401", async () => {
    const api = setupApi();
    const me = api("auth.me.get");
    me.mockResolvedValue(apiOk(authSession({ id: "viewer" }).data));
    const login = createRoute({ getParentRoute: () => rootRoute, path: "/login", component: () => null });
    const home = createRoute({ getParentRoute: () => authGuardRoute, path: "/", component: () => <div>Catalog</div> });
    let ready!: (value: boolean) => void;
    vi.mocked(waitForManifestReady).mockReturnValueOnce(new Promise((resolve) => { ready = resolve; }));
    const router = createRouter({
      routeTree: rootRoute.addChildren([authGuardRoute.addChildren([home, playerRoute]), login]),
      history: createMemoryHistory({ initialEntries: ["/"] }),
    });
    const cache = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: 30_000 } } });
    render(
      <QueryClientProvider client={cache}>
        <ThemeProvider><RouterProvider router={router} /></ThemeProvider>
      </QueryClientProvider>,
    );
    await screen.findByText("Catalog");
    await act(async () => { await router.navigate({ to: "/player/$id", params: { id: "item-1" } }); });
    await waitFor(() => expect(waitForManifestReady).toHaveBeenCalledOnce());
    expect(api("playback.items.playback_sync.post")).toHaveBeenCalledOnce();
    expect(hlsMockRef.current).toBeNull();
    await act(async () => { ready(true); });
    const stage = await screen.findByTestId("player-stage");
    const video = videoEl();
    await waitFor(() => expect(hlsMockRef.current?.attachMedia).toHaveBeenCalledWith(video));
    const hls = hlsMockRef.current;
    setMediaState(2590, 42);
    me.mockResolvedValueOnce({ response: new Response(null, { status: 503 }) });
    await act(() => cache.invalidateQueries({ queryKey: authKeys.me }));
    const retry = await within(stage).findByRole("button", { name: strings.error.retry });
    expect(videoEl()).toBe(video);
    fireEvent.click(retry);
    await waitFor(() => expect(retry).not.toBeInTheDocument());
    expect(videoEl()).toBe(video);
    expect(video.currentTime).toBe(42);
    expect(hlsMockRef.current).toBe(hls);
    expect(hls?.destroy).not.toHaveBeenCalled();
    expect(api("streaming.items.hls.get")).toHaveBeenCalledOnce();

    me.mockResolvedValue({ response: new Response(null, { status: 401 }) });
    await act(() => cache.invalidateQueries({ queryKey: authKeys.me }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/login"));
    expect(router.state.location.search).toMatchObject({ reason: "expired", redirect: "/player/item-1" });
    expect(video).not.toBeInTheDocument();
    expect(hls?.destroy).toHaveBeenCalled();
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
    // No saved position → the session starts at 0 once the resume decision
    // settles.
    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 0 }),
      ),
    );
    expect(api("subtitles.items.subtitles.get")).toHaveBeenCalledWith("item-1");
    expect(api("items.trickplay.get")).toHaveBeenCalledWith("item-1");
    expect(api("playback.items.next_up.get")).toHaveBeenCalledWith("item-1", { signal: expect.any(AbortSignal) });
    expect(api("playback.items.playback_sync.post")).toHaveBeenCalledWith("item-1");
    expect(resultRef.current?.sessionStart).toBe(0);
    expect(resultRef.current?.subtitleTracks).toHaveLength(1);
    expect(resultRef.current?.trickplay).toBeNull();
    expect(resultRef.current?.nextUp?.id).toBe("item-2");
    // The seek-bar/timer total comes from the probed duration, never the growing
    // transcode window.
    expect(resultRef.current?.state.duration).toBe(2_590);
  });

  it("does not fetch anything when the item id is empty", () => {
    const api = setupApi();
    renderPlayer("");
    expect(api("items.getById.get")).not.toHaveBeenCalled();
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
  });

  it("falls back to HLS when the probe verdict is failed", async () => {
    const api = setupApi();
    api("items.technical_info.get").mockResolvedValue({
      data: { probe_state: "failed", probe_attempts: 1, audio_tracks: [], subtitle_tracks: [] },
      error: undefined,
    });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() =>
      expect(resultRef.current?.state.playback).toEqual({
        mode: "hls",
        reason: "probe_unavailable",
      }),
    );
    await waitFor(() => expect(api("streaming.items.hls.get")).toHaveBeenCalled());
  });

  it("creates an HLS instance and attaches the master playlist to the video", async () => {
    setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);

    const hls = hlsMockRef.current;
    expect(hls?.loadSource).toHaveBeenCalledWith("/api/v1/hls/sess-1/master.m3u8");
    expect(hls?.attachMedia).toHaveBeenCalledWith(videoEl());
    // Manifest retries cover transient failures after the warm-up poll.
    expect(hls?.config?.manifestLoadingMaxRetry).toBe(8);
    // The lazy transcode playlist has no ENDLIST until the file is done;
    // anchoring to the window start avoids the live-edge skip (~3 segments).
    expect(hls?.config?.startPosition).toBe(0);
  });

  it.each([true, false])("keeps fallback HLS when audio metadata recovers (playing: %s)", async (playing) => {
    const api = setupApi();
    const info = api("items.technical_info.get");
    info.mockRejectedValue(new Error("probe unavailable"));
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    const mint = api("streaming.items.hls.get");
    expect(mint.mock.calls[0]?.[1]).toMatchObject({ start_seconds: 0 });
    expect(mint.mock.calls[0]?.[1]).not.toHaveProperty("audio_index");
    const video = videoEl();
    fireEvent.canPlay(video);
    fireEvent.play(video);
    setMediaState(2590, 85);
    if (!playing) fireEvent.pause(video);
    await waitFor(() => expect(resultRef.current?.state.playing).toBe(playing));
    const first = hlsMockRef.current;
    const load = vi.spyOn(video, "load");
    const saves = api("playback.items.playback_sync.put");
    const saved = saves.mock.calls.length;
    playSpy.mockClear();
    info.mockResolvedValue(apiOk({
      probe_state: "ok", preferred_audio_index: 4,
      audio_tracks: [
        { track_index: 1, language: "eng", codec: "aac", channels: 2 },
        { track_index: 4, language: "fra", codec: "ac3", channels: 6 },
      ],
      summary: { container: "matroska", video_codec: "h264", audio_codec: "aac", duration_seconds: 2590 },
    }));
    await act(async () => {
      onlineManager.setOnline(false);
      onlineManager.setOnline(true);
    });
    await waitFor(() => expect(resultRef.current?.audioTracks).toHaveLength(2));
    expect(mint).toHaveBeenCalledOnce();
    expect(first?.destroy).not.toHaveBeenCalled();
    expect(load).not.toHaveBeenCalled();
    expect(playSpy).not.toHaveBeenCalled();
    expect(saves).toHaveBeenCalledTimes(saved);
    expect(video.currentTime).toBe(85);
    expect(resultRef.current?.state.position).toBe(85);
    expect(resultRef.current?.state.playing).toBe(playing);
    expect(resultRef.current?.activeAudio).toBeNull();

    // Let the paused case exercise rollback to the original unmapped stream.
    if (!playing) mint.mockResolvedValueOnce({ error: { code: "forbidden", message: "denied" } });
    act(() => resultRef.current?.actions.setAudio("4"));
    await waitFor(() => expect(mint.mock.calls[1]?.[1]).toMatchObject({ audio_index: 4, start_seconds: 85 }));
    if (!playing) {
      await waitFor(() => expect(mint.mock.calls[2]?.[1]).toMatchObject({ start_seconds: 85 }));
      expect(mint.mock.calls[2]?.[1]).not.toHaveProperty("audio_index");
      expect(await screen.findByText(strings.player.audioSwitchFailed)).toBeInTheDocument();
    }
    await waitForHls(resultRef);
    expect(resultRef.current?.activeAudio).toBe(playing ? "4" : null);
    expect(resultRef.current?.state.position).toBe(85);
    expect(api("playback.items.playback_sync.post")).toHaveBeenCalledOnce();
    act(() => resultRef.current?.actions.open("item-2"));
    await waitFor(() => expect(mint).toHaveBeenLastCalledWith("item-2", expect.objectContaining({
      audio_index: 4, start_seconds: 0,
    })));
  });

  it("keeps the active HLS reader and playhead when the network reconnects", async () => {
    const api = setupApi();
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    fireEvent.canPlay(videoEl());
    fireEvent.play(videoEl());
    setMediaState(2590, 85);
    const first = hlsMockRef.current;
    const mint = api("streaming.items.hls.get");
    mint.mockResolvedValue({ data: mockHlsSession({
      session_id: "replacement",
      master_playlist_url: "/api/v1/hls/replacement/master.m3u8",
    }) });
    await act(async () => {
      onlineManager.setOnline(false);
      onlineManager.setOnline(true);
    });
    expect(mint).toHaveBeenCalledTimes(1);
    expect(hlsMockRef.current).toBe(first);
    expect(videoEl().currentTime).toBe(85);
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

  it("switches after HLS resume at the live playhead and applies only the latest near-end seek", async () => {
    const api = setupApi();
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState) });
    api("items.technical_info.get").mockResolvedValue(apiOk({
      probe_state: "ok", preferred_audio_index: 1,
      audio_tracks: [{ track_index: 1, codec: "aac" }, { track_index: 4, codec: "ac3" }],
      summary: { container: "matroska", video_codec: "h264", duration_seconds: 2590 },
    }));
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    act(() => resultRef.current?.actions.resumeFromPosition(754));
    await waitForHls(resultRef);
    fireEvent.canPlay(videoEl());
    setMediaState(2590, 1834);
    fireEvent.pause(videoEl());
    playSpy.mockClear();
    const starts = api("streaming.items.hls.get");
    starts.mockImplementation(async () => ({ data: mockHlsSession({ start_seconds: 2580 }) }));
    const initial = hlsMockRef.current;
    act(() => resultRef.current?.actions.setAudio("4"));
    await waitFor(() => expect(starts).toHaveBeenLastCalledWith("item-1", expect.objectContaining({
      audio_index: 4, start_seconds: 2588,
    })));
    await waitForHls(resultRef);
    expect(hlsMockRef.current).not.toBe(initial);
    setMediaState(2590, 0);
    act(() => resultRef.current?.actions.seek(2586));
    await waitForHls(resultRef);
    fireEvent(window, new Event("pagehide"));
    await waitFor(() => expect(api("playback.items.playback_sync.put")).toHaveBeenCalledWith(
      "item-1", expect.objectContaining({ position_seconds: 2586 }), { keepalive: true },
    ));
    act(() => resultRef.current?.actions.setAudio("1"));
    await waitFor(() => expect(starts).toHaveBeenLastCalledWith("item-1", expect.objectContaining({
      audio_index: 1, start_seconds: 2586,
    })));
    await waitForHls(resultRef);
    fireEvent.canPlay(videoEl());
    expect(videoEl().currentTime).toBe(6);
    expect(playSpy).not.toHaveBeenCalled();
    expect(api("playback.items.playback_sync.post")).toHaveBeenCalledOnce();
  });

  it("switches absolute audio tracks at content time without a new playback launch", async () => {
    const api = setupApi();
    api("items.technical_info.get").mockResolvedValue(apiOk({
      probe_state: "ok", preferred_audio_index: 4,
      audio_tracks: [
        {track_index: 1, language: "eng", codec: "aac", channels: 2},
        {track_index: 4, language: "fra", codec: "ac3", channels: 6},
      ],
      summary: { container: "matroska", video_codec: "h264", audio_codec: "aac", duration_seconds: 2590 },
    }));
    const {resultRef} = renderPlayer("item-1");
    await waitForHls(resultRef);
    expect(resultRef.current?.activeAudio).toBe("4");
    const starts = api("streaming.items.hls.get");
    expect(starts).toHaveBeenCalledWith("item-1", expect.objectContaining({audio_index: 4}));
    setMediaState(2590, 123.5);
    fireEvent.pause(videoEl());
    playSpy.mockClear();
    act(() => resultRef.current?.actions.setAudio("1"));
    await waitFor(() => expect(starts).toHaveBeenCalledWith("item-1", expect.objectContaining({
      audio_index: 1, start_seconds: 123.5, playback_sync: true,
    })));
    await waitForHls(resultRef);
    expect(playSpy).not.toHaveBeenCalled();
    expect(resultRef.current?.activeAudio).toBe("1");
    act(() => resultRef.current?.actions.togglePlay());
    fireEvent.canPlay(videoEl());
    expect(playSpy).toHaveBeenCalledOnce();
    expect(api("playback.items.playback_sync.post")).toHaveBeenCalledOnce();
  });

  it.each([false, true])("retains a paused seek through a remux switch (rollback: %s)", async (fail) => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    api("items.technical_info.get").mockResolvedValue(apiOk({
      probe_state: "ok", preferred_audio_index: 1,
      audio_tracks: [
        {track_index: 1, language: "eng", codec: "aac"},
        {track_index: 7, language: "fra", codec: "aac"},
      ],
      summary: { container: "mp4", video_codec: "h264", audio_codec: "aac", duration_seconds: 2590 },
    }));
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.playback?.mode).toBe("direct"));
    fireEvent.canPlay(videoEl());
    setMediaState(2590, 80);
    fireEvent.pause(videoEl());
    playSpy.mockClear();
    act(() => resultRef.current?.actions.setAudio("7"));
    await waitFor(() => expect(videoEl().src).toContain("audio_index=7"));
    expect(videoEl().src).toContain("start_seconds=80");
    act(() => resultRef.current?.actions.seek(92));
    await waitFor(() => expect(videoEl().src).toContain("start_seconds=92"));
    if (fail) {
      Object.defineProperty(videoEl(), "error", { configurable: true, value: { code: 3 } });
      fireEvent.error(videoEl());
      await waitFor(() => expect(resultRef.current?.activeAudio).toBe("1"));
      expect(await screen.findByText(strings.player.audioSwitchFailed)).toBeInTheDocument();
    }
    fireEvent.canPlay(videoEl());
    if (fail) expect(videoEl().currentTime).toBe(92);
    expect(playSpy).not.toHaveBeenCalled();
    expect(api("playback.items.playback_sync.post")).toHaveBeenCalledOnce();
  });

  it("plans a manual stereo to multichannel switch using the selected codec and channels", async () => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    const plan = vi.spyOn(directPlay, "explainPlaybackMode");
    api("items.technical_info.get").mockResolvedValue(apiOk({
      probe_state: "ok", preferred_audio_index: 1,
      audio_tracks: [
        { track_index: 1, codec: "aac", channels: 2 },
        { track_index: 7, codec: "ac3", channels: 6 },
      ],
      summary: { container: "mp4", video_codec: "h264", audio_codec: "aac", audio_channels: 2, duration_seconds: 2590 },
    }));
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.playback?.mode).toBe("direct"));
    fireEvent.canPlay(videoEl());
    act(() => resultRef.current?.actions.setAudio("7"));
    expect(plan).toHaveBeenLastCalledWith(videoEl(), expect.objectContaining({ audio_codec: "ac3", audio_channels: 6 }), true);
  });

  it("returns to the working audio after a failed switch", async () => {
    const api = setupApi();
    api("items.technical_info.get").mockResolvedValue(apiOk({
      probe_state: "ok", preferred_audio_index: 1,
      audio_tracks: [{track_index: 1, codec: "aac"}, {track_index: 5, codec: "ac3"}],
      summary: {container: "matroska", video_codec: "h264", duration_seconds: 2590},
    }));
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    setMediaState(2590, 90);
    const starts = api("streaming.items.hls.get");
    starts.mockResolvedValueOnce({ error: { code: "forbidden", message: "denied" } });
    act(() => resultRef.current?.actions.setAudio("5"));
    await waitFor(() => expect(starts).toHaveBeenLastCalledWith("item-1", expect.objectContaining({
      audio_index: 1, start_seconds: 90, playback_sync: true,
    })));
    expect(resultRef.current?.activeAudio).toBe("1");
    expect(await screen.findByText(strings.player.audioSwitchFailed)).toBeInTheDocument();
  });

  it("probes canPlayType with a single codecs parameter (RFC 6381 hints)", async () => {
    const api = setupApi();
    const canPlay = vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    api("items.technical_info.get").mockResolvedValue({
      data: {
        probe_state: "ok",
        probe_attempts: 0,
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

    // The probe must carry EXACTLY one codecs parameter: a second codecs= makes
    // a malformed media type that Chrome's strict parser rejects, so direct play
    // never engages.
    const probe = canPlay.mock.calls[0]?.[0];
    expect(probe).toBe('video/mp4; codecs="avc1.64001F, mp4a.40.2"');
    expect(probe.match(/codecs=/g)).toHaveLength(1);
  });

  it("direct-plays a compatible source without minting an HLS session", async () => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    api("items.technical_info.get").mockResolvedValue({
      data: {
        probe_state: "ok",
        probe_attempts: 0,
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
    fireEvent(videoEl(), new Event("canplay"));
    await waitFor(() => expect(playSpy).toHaveBeenCalled());
  });

  it.each(["direct", "remux"])("keeps %s paused through a keyboard seek and rebuffer", async (mode) => {
    setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((probe) =>
      mode === "direct" || probe.startsWith("video/mp4") ? "probably" : "",
    );
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.playback?.mode).toBe(mode));
    // Mode selection can finish while playback discovery is still pending.
    // A real element only emits canplay after its source is attached.
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    const video = videoEl();
    let paused = true;
    Object.defineProperty(video, "paused", { get: () => paused });
    Object.defineProperty(video, "buffered", { value: { length: 1, end: () => 120 } });
    playSpy.mockImplementation(() => {
      paused = false;
      fireEvent.play(video);
      return Promise.resolve();
    });
    vi.mocked(video.pause).mockImplementation(() => {
      paused = true;
      fireEvent.pause(video);
    });
    fireEvent.canPlay(video);
    expect(video.paused).toBe(false);
    setMediaState(2590, 53);
    fireEvent.keyDown(window, { key: " " });
    expect(video.paused).toBe(true);
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(video.currentTime).toBe(63);
    fireEvent.seeked(video);
    fireEvent.canPlay(video);
    fireEvent.waiting(video);
    fireEvent.canPlay(video);
    expect(video.paused).toBe(true);
    expect(playSpy).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(window, { key: " " });
    expect(video.paused).toBe(false);
  });

  it("does not retry blocked direct autoplay on later readiness events", async () => {
    setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    playSpy.mockRejectedValueOnce(new DOMException("Blocked", "NotAllowedError"));
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.playback?.mode).toBe("direct"));
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    fireEvent.canPlay(videoEl());
    fireEvent.canPlay(videoEl());
    expect(playSpy).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(window, { key: " " });
    expect(playSpy).toHaveBeenCalledTimes(2);
  });

  it("resumes in direct mode by seeking the element once metadata arrives", async () => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    api("items.technical_info.get").mockResolvedValue({
      data: {
        probe_state: "ok",
        probe_attempts: 0,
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
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState), error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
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
        probe_state: "ok",
        probe_attempts: 0,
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
        probe_state: "ok",
        probe_attempts: 0,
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
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState), error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    act(() => {
      resultRef.current?.actions.resumeFromPosition(754);
    });
    await waitFor(() => expect(videoEl().src).toContain("/stream"));
    fireEvent(videoEl(), new Event("canplay"));
    expect(videoEl().currentTime).toBe(754);

    // Direct play seeks natively — media time IS content time. Driving the media
    // to 800 s must read as 800 s (not 754+800) and the total must stay 2,590 s;
    // double-counting the resume offset inflated both.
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
        probe_state: "ok",
        probe_attempts: 0,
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
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState), error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.playback?.mode).toBe("remux"));
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    act(() => {
      resultRef.current?.actions.resumeFromPosition(754);
    });
    await waitFor(() => expect(videoEl().src).toContain("start_seconds=754"));

    // Growing: the session window starts at the anchor, so media time is offset
    // by it, and the seek bar is inert until the file finalizes.
    expect(resultRef.current?.sessionStart).toBe(754);
    expect(resultRef.current?.seekingDisabled).toBe(true);
    fireEvent.canPlay(videoEl());
    expect(playSpy).toHaveBeenCalledOnce();
    fireEvent.play(videoEl());
    setMediaState(2_590, 46); // media 46 = content 800
    await waitFor(() => expect(resultRef.current?.state.position).toBe(800));

    // The job finishes: the src is re-pointed at the finalized file, which
    // restores the media position through the pendingSeek machinery.
    await waitFor(() => expect(resultRef.current?.seekingDisabled).toBe(false), { timeout: 5_000 });
    await waitFor(() => expect(videoEl().src).toContain("final=1"));
    fireEvent.pause(videoEl()); // unloading the growing source
    fireEvent(videoEl(), new Event("canplay"));
    expect(videoEl().currentTime).toBe(46);
    fireEvent.canPlay(videoEl());
    expect(playSpy).toHaveBeenCalledTimes(2);
  });

  it("re-anchors a finalized remux at chapter zero before saving replay in content time", async () => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((probe) =>
      probe.startsWith("video/mp4") ? "maybe" : "",
    );
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(
      new Response(null, { headers: { "accept-ranges": "bytes" } }),
    ));
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState) });
    const put = api("playback.items.playback_sync.put");
    put.mockResolvedValueOnce({
      data: { ...snapshot({ ...mockPlaybackState, completed: true, position_seconds: 2590 }, 2), outcome: "applied" },
      response: new Response(),
    });
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    act(() => { resultRef.current?.actions.resumeFromPosition(754); });
    await waitFor(() => expect(videoEl().src).toContain("start_seconds=754"));
    await waitFor(() => expect(resultRef.current?.seekingDisabled).toBe(false), { timeout: 3000 });
    fireEvent.canPlay(videoEl());
    fireEvent.play(videoEl());
    setMediaState(1836, 1836);
    await act(async () => { fireEvent.ended(videoEl()); });
    expect(put).toHaveBeenCalledWith("item-1", expect.objectContaining({
      intent: "progress", position_seconds: 2590, base_revision: 1,
    }), { keepalive: true });
    act(() => { resultRef.current?.actions.seekExact(0); });
    const url = new URL(videoEl().src);
    expect(url.searchParams.get("start_seconds")).toBeNull();
    expect(url.searchParams.get("final")).toBeNull();
    expect(url.searchParams.get("container")).toBe("mp4");
    expect(resultRef.current?.sessionStart).toBe(0);
    expect(resultRef.current?.seekingDisabled).toBe(true);
    fireEvent.canPlay(videoEl());
    fireEvent.play(videoEl());
    setMediaState(2590, 315);
    fireEvent.pause(videoEl());
    expect(put).toHaveBeenCalledTimes(2);
    expect(put).toHaveBeenLastCalledWith("item-1", expect.objectContaining({
      intent: "replay", position_seconds: 315, base_revision: 2,
    }), { keepalive: true });
  });

  it("position ticks re-render only the telemetry context, not the chrome", async () => {
    setupApi();
    const { resultRef, split } = renderPlayer("item-1");
    await waitForHls(resultRef);

    // Settle every other state change first — buffering is the last thing that
    // can flip during attach, so the ticks below are pure position updates.
    fireEvent(videoEl(), new Event("canplay"));
    await waitFor(() => expect(resultRef.current?.state.buffering).toBe(false));

    // Anchor the baseline on the first tick's render, then tick again: the
    // second must hand out the same main-context objects — only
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
    // refetchOnWindowFocus default), minting a NEW session and re-attaching the
    // video at the session start — playback jumped back after every tab switch.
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
    // lazily-paced transcode) — the selector stays on the user's Auto.
    act(() => {
      hlsMockRef.current?.emit("hlsLevelSwitched", { level: 0 });
    });
    expect(resultRef.current?.activeQuality).toBe("auto");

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

    expect(resultRef.current?.activeQuality).toBe("auto");

    act(() => {
      hlsMockRef.current?.emit("hlsLevelSwitched", { level: 0 });
    });
    expect(resultRef.current?.activeQuality).toBe("auto");

    act(() => {
      resultRef.current?.actions.setQuality("1");
    });
    act(() => {
      hlsMockRef.current?.emit("hlsLevelSwitched", { level: 0 });
    });
    expect(resultRef.current?.activeQuality).toBe("1");
  });

  it("starts a new viewer at zero after interrupted continue-watching discovery", async () => {
    const api = setupApi();
    const get = api("playback.items.playback_sync.post");
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    get.mockImplementationOnce(async () => {
      await held;
      return { data: snapshot(mockPlaybackState) };
    }).mockResolvedValue({ data: { ...snapshot(), viewer_id: "other" } });
    const first = renderPlayer("item-1");
    await waitFor(() => expect(get).toHaveBeenCalledOnce());
    first.unmount();
    const { resultRef } = renderPlayer("item-1", "other");
    release();
    await waitForHls(resultRef);
    expect(resultRef.current?.state.resumeOpen).toBe(false);
    expect(api("streaming.items.hls.get")).toHaveBeenCalledWith("item-1", expect.objectContaining({ start_seconds: 0 }));
  });

  it("retries the session request when the transcode slot is busy", async () => {
    const api = setupApi();
    // A 503 means another session (usually our own just-ended one after a quick
    // back/forward) still holds the transcode slot — the player waits it out
    // instead of surfacing a failure overlay.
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
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState), error: undefined });

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    expect(resultRef.current?.shouldOfferResume).toBe(true);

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

  it("mints exactly one session at the new item's anchor when navigating between items", async () => {
    const api = setupApi();
    // Auto-resume, as in the repro: B must mint at its saved position, not A's anchor.
    seedPreferences(api, [
      { key: "playback.resume_behaviour", value: "resume", source: "profile", kind: "oneof", section: "playback" },
    ]);
    api("items.getById.get").mockImplementation(async (id: string) => ({
      data: mockItem({ id, title: id === "item-2" ? "Second Movie" : "Test Movie" }),
      error: undefined,
    }));
    api("playback.items.playback_sync.post").mockImplementation(async (id: string) =>
      id === "item-2"
        ? { data: snapshot({ ...mockPlaybackState, media_item_id: "item-2", position_seconds: 600 }), error: undefined }
        : { data: snapshot() },
    );

    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
      "item-1",
      expect.objectContaining({ start_seconds: 0 }),
    );

    // Client-side move: the provider (and item A's state) survives.
    act(() => {
      resultRef.current?.actions.open("item-2");
    });

    const mintsForB = () =>
      api("streaming.items.hls.get").mock.calls.filter(([itemId]) => itemId === "item-2");

    await waitFor(() => expect(resultRef.current?.item?.id).toBe("item-2"));
    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-2",
        expect.objectContaining({ start_seconds: 600 }),
      ),
    );
    // A stale anchor would mint B at A's 0 s first and waste a transcode slot.
    expect(mintsForB()).toHaveLength(1);
    expect(mintsForB()[0][1]).toMatchObject({ start_seconds: 600 });
  });

  it("restart from the resume dialog starts a session at the beginning", async () => {
    const api = setupApi();
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState), error: undefined });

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
    api("playback.items.playback_sync.post").mockResolvedValue({
      data: snapshot({ ...mockPlaybackState, completed: true }),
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

    // Transcode window so far: [0, 120]; a seek inside the buffered region is a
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

    const firstHls = hlsMockRef.current;
    fireEvent.play(videoEl());
    setMediaState(120, 100); // window edge = 120s
    fireEvent.pause(videoEl());
    playSpy.mockClear();
    act(() => {
      resultRef.current?.actions.seek(2_000);
    });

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
    await waitFor(() => expect(hlsMockRef.current).not.toBe(firstHls));
    await waitForHls(resultRef);
    fireEvent.canPlay(videoEl());
    expect(playSpy).not.toHaveBeenCalled();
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
    // The default starts at the TOP tier — the ladder lists highest-first, so
    // index 0 (a `length - 1` default forced the bottom tier).
    expect(hlsMockRef.current?.currentLevel).toBe(0);

    act(() => {
      resultRef.current?.actions.setQuality("1");
    });
    // Manual switches wait for the target tier's segment (playlist poll) then
    // defer to the next fragment boundary (nextLevel), so the current quality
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

  it.each(["direct", "remux"])("recovers a failed %s once at the absolute position", async (mode) => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((probe) =>
      mode === "direct" || probe.startsWith("video/mp4") ? "probably" : "",
    );
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState) });
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    act(() => resultRef.current?.actions.resumeFromPosition(754));
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    const video = videoEl();
    fireEvent.canPlay(video);
    fireEvent.play(video);
    setMediaState(2590, mode === "direct" ? 800 : 46);
    Object.defineProperty(video, "error", { value: { code: 2 } });
    fireEvent.error(video);
    fireEvent.error(video);
    await waitForHls(resultRef);
    expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
      "item-1", expect.objectContaining({ start_seconds: 800 }),
    );
    expect(api("streaming.items.hls.get")).toHaveBeenCalledTimes(1);
    expect(playSpy).toHaveBeenCalledTimes(2);
    fireEvent.error(video);
    await waitFor(() => expect(resultRef.current?.state.videoError).toBe(strings.player.streamError));
    expect(api("streaming.items.hls.get")).toHaveBeenCalledTimes(1);
  });

  it("keeps paused HLS alive past the idle deadline without playing or minting again", async () => {
    const api = setupApi();
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const { resultRef, unmount } = renderPlayer("item-1");
    try {
      await vi.waitFor(() => expect(resultRef.current?.state.isHlsReady).toBe(true));
      await vi.waitFor(() => expect(hlsMockRef.current).not.toBeNull());
      fireEvent.play(videoEl());
      fireEvent.pause(videoEl());
      playSpy.mockClear();
      await act(() => vi.advanceTimersByTimeAsync(360_000));
      expect(api("streaming.hls.path.get")).toHaveBeenCalledTimes(12);
      expect(api("streaming.items.hls.get")).toHaveBeenCalledTimes(1);
      expect(playSpy).not.toHaveBeenCalled();
    } finally {
      unmount();
      vi.useRealTimers();
    }
  });

  it.each([123, 240, 32, 0])("keeps an expired paused source idle and resumes at the latest target %i", async (target) => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    const video = videoEl();
    fireEvent.canPlay(video);
    fireEvent.play(video);
    setMediaState(2590, 123);
    fireEvent.pause(video);
    Object.defineProperty(video, "error", { value: { code: 2 } });
    fireEvent.error(video);
    expect(resultRef.current?.state.videoError).toBeNull();
    if (target !== 123) act(() => resultRef.current?.actions.seek(target));
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
    act(() => resultRef.current?.actions.togglePlay());
    await waitForHls(resultRef);
    expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
      "item-1", expect.objectContaining({ start_seconds: target }),
    );
  });

  it.each(["pagehide", "close", "unmount"])("saves the deferred content seek on %s", async (exit) => {
    const api = setupApi();
    const remux = exit === "unmount";
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((probe) =>
      !remux || probe.startsWith("video/mp4") ? "probably" : "",
    );
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState) });
    const put = api("playback.items.playback_sync.put");
    put.mockImplementation(async (_, cmd: { position_seconds: number; base_revision: number }) => ({
      response: new Response(),
      data: { ...snapshot({ ...mockPlaybackState, position_seconds: cmd.position_seconds }, cmd.base_revision + 1), outcome: "applied" },
    }));
    const { resultRef, unmount } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    act(() => resultRef.current?.actions.resumeFromPosition(754));
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    const video = videoEl();
    fireEvent.canPlay(video);
    fireEvent.play(video);
    setMediaState(2590, remux ? 46 : 800);
    await act(async () => { fireEvent.pause(video); });
    Object.defineProperty(video, "error", { value: { code: 2 } });
    fireEvent.error(video);
    act(() => resultRef.current?.actions.seek(240));
    fireEvent.timeUpdate(video);
    expect(resultRef.current?.state.position).toBe(240);
    await act(async () => {
      if (exit === "pagehide") window.dispatchEvent(new Event("pagehide"));
      else if (exit === "close") resultRef.current?.actions.leave();
      else unmount();
    });
    expect(put).toHaveBeenLastCalledWith("item-1", expect.objectContaining({ position_seconds: 240 }), expect.anything());
  });

  it.each(["mint", "manifest", "close", "seek"])("respects intent during recovery: %s", async (step) => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    const video = videoEl();
    fireEvent.canPlay(video);
    fireEvent.play(video);
    setMediaState(2590, 123);
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    const mint = api("streaming.items.hls.get");
    if (step === "manifest") vi.mocked(waitForManifestReady).mockReturnValueOnce(held.then(() => true));
    else mint.mockImplementationOnce(async () => {
      await held;
      return { data: mockHlsSession({ start_seconds: 123, session_id: "late" }) };
    });
    Object.defineProperty(video, "error", { value: { code: 2 } });
    fireEvent.error(video);
    await waitFor(() => expect(step === "manifest" ? waitForManifestReady : mint).toHaveBeenCalledOnce());
    playSpy.mockClear();
    fireEvent.pause(video); // Native load() unloaded the previous source.
    expect(resultRef.current?.state.playing).toBe(true);
    act(() => {
      if (step === "close") resultRef.current?.actions.leave();
      else if (step === "seek") resultRef.current?.actions.seekBy(10);
      else resultRef.current?.actions.togglePlay();
    });
    await act(async () => { release(); await held; });
    const detach = api("streaming.hls.deleteById.delete");
    if (step === "close" || step === "seek") {
      await waitFor(() => expect(detach).toHaveBeenCalledWith(
        "late", expect.objectContaining({ client_session_id: expect.any(String) }), { keepalive: true },
      ));
      if (step === "close") {
        expect(waitForManifestReady).not.toHaveBeenCalled();
        return;
      }
      expect(mint).toHaveBeenLastCalledWith("item-1", expect.objectContaining({ start_seconds: 133 }));
    }
    await waitForHls(resultRef);
    if (step !== "seek") {
      expect(resultRef.current?.state.playing).toBe(false);
      expect(playSpy).not.toHaveBeenCalled();
      act(() => resultRef.current?.actions.togglePlay());
      expect(playSpy).toHaveBeenCalledOnce();
    }
  });

  it.each(["pause", "seek", "close"])("honors %s while checking access for recovery", async (action) => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    const video = videoEl();
    fireEvent.canPlay(video);
    fireEvent.play(video);
    setMediaState(2590, 100);
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    const check = vi.fn(async () => {
      await held;
      return { data: mockItem() };
    });
    api("items.getById.get").mockImplementationOnce(check);
    Object.defineProperty(video, "error", { value: { code: 2 } });
    fireEvent.error(video);
    await waitFor(() => expect(check).toHaveBeenCalledOnce());
    act(() => {
      if (action === "pause") resultRef.current?.actions.togglePlay();
      if (action === "close") resultRef.current?.actions.leave();
      if (action === "seek") {
        resultRef.current?.actions.seek(0);
        resultRef.current?.actions.seekBy(10);
      }
    });
    await act(async () => { release(); await held; });
    const mint = api("streaming.items.hls.get");
    if (action !== "seek") expect(mint).not.toHaveBeenCalled();
    if (action === "close") return;
    if (action === "pause") {
      expect(resultRef.current?.state.playing).toBe(false);
      act(() => resultRef.current?.actions.togglePlay());
    }
    await waitForHls(resultRef);
    expect(mint).toHaveBeenCalledOnce();
    expect(mint).toHaveBeenCalledWith("item-1", expect.objectContaining({ start_seconds: action === "seek" ? 10 : 100 }));
  });

  it.each(["checking", "paused"])("retires %s recovery when a growing remux finalizes", async (phase) => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((probe) =>
      probe.startsWith("video/mp4") ? "maybe" : "",
    );
    vi.stubGlobal("fetch", vi.fn()
      .mockResolvedValueOnce(new Response(null, { headers: { "accept-ranges": "none" } }))
      .mockResolvedValue(new Response(null, { headers: { "accept-ranges": "bytes" } })));
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    const video = videoEl();
    fireEvent.canPlay(video);
    fireEvent.play(video);
    if (phase === "paused") fireEvent.pause(video);
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    api("items.getById.get").mockImplementationOnce(async () => {
      await held;
      return { data: mockItem() };
    });
    Object.defineProperty(video, "error", { value: { code: 2 } });
    fireEvent.error(video);
    act(() => resultRef.current?.actions.seek(152));
    await waitFor(() => expect(video.src).toContain("final=1"), { timeout: 5000 });
    await act(async () => { release(); await held; });
    fireEvent.canPlay(video);
    expect(video.currentTime).toBe(152);
    expect(playSpy).toHaveBeenCalledTimes(phase === "paused" ? 1 : 2);
    expect(resultRef.current?.state.playback?.mode).toBe("remux");
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
  });

  it("rechecks a transient access failure and recovers with a single Retry", async () => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    api("items.getById.get").mockRejectedValueOnce(new TypeError("network"));
    Object.defineProperty(videoEl(), "error", { value: { code: 2 } });
    fireEvent.error(videoEl());
    await waitFor(() => expect(resultRef.current?.state.videoError).toBe(strings.player.streamError));
    act(() => resultRef.current?.actions.dismissError());
    await waitForHls(resultRef);
    expect(resultRef.current?.state.videoError).toBeNull();
    expect(api("streaming.items.hls.get")).toHaveBeenCalledOnce();
  });

  it.each(["unauthorized", "forbidden", "service_unavailable"])("handles %s at the HLS mint after access succeeds", async (code) => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    const mint = api("streaming.items.hls.get");
    mint.mockResolvedValueOnce({ error: { code, message: code } });
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    Object.defineProperty(videoEl(), "error", { value: { code: 2 } });
    fireEvent.error(videoEl());
    if (code === "service_unavailable") {
      await waitFor(() => expect(resultRef.current?.state.isHlsReady).toBe(true), { timeout: 3000 });
      expect(mint).toHaveBeenCalledTimes(2);
    } else {
      await waitFor(() => expect(resultRef.current?.hlsError).toBe(true));
      expect(mint).toHaveBeenCalledOnce();
    }
  });

  it("does not mint a recovery session after access is revoked", async () => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    api("items.getById.get").mockResolvedValue({ error: { code: "forbidden", message: "denied" } });
    Object.defineProperty(videoEl(), "error", { value: { code: 4 } });
    fireEvent.error(videoEl());
    await waitFor(() => expect(resultRef.current?.state.videoError).toBe(strings.player.streamError));
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
  });

  it("falls back to HLS when direct play errors and the user retries", async () => {
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    const api = setupApi();
    const { resultRef } = renderPlayer("item-1");

    // Direct mode: no HLS session minted and the element points at the range
    // stream — asserting the src proves the direct branch engaged.
    await waitFor(() => {
      expect(videoEl().getAttribute("src")).toBe("/api/v1/items/item-1/stream?playback_sync=true");
    });
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();

    fireEvent.canPlay(videoEl());
    expect(playSpy).toHaveBeenCalledOnce();
    fireEvent(videoEl(), new Event("error"));
    await waitFor(() => expect(resultRef.current?.state.videoError).toBe(strings.player.streamError));

    // Retry in direct mode: there is no HLS session to re-mint, so the player
    // falls back to the transcode pipeline.
    act(() => {
      resultRef.current?.actions.dismissError();
    });

    await waitFor(() => expect(api("streaming.items.hls.get")).toHaveBeenCalled());
    await waitForHls(resultRef);
    expect(resultRef.current?.state.videoError).toBeNull();
    expect(hlsMockRef.current?.loadSource).toHaveBeenCalled();
    expect(playSpy).toHaveBeenCalledTimes(2);
  });

  it.each(["ended", "zero", "fenced zero", "credits", "window start"])("handles a remote completion on Play at %s", async (at) => {
    const api = setupApi();
    const put = api("playback.items.playback_sync.put");
    const remote = snapshot({ ...mockPlaybackState, completed: true, position_seconds: 2590 }, 2);
    let resolveRenewal = () => {};
    const renewal = new Promise<void>((resolve) => { resolveRenewal = resolve; });
    api("playback.items.playback_sync.post")
      .mockResolvedValueOnce({ data: { ...snapshot(at === "window start" ? mockPlaybackState : undefined), launch_id: "first" } })
      .mockImplementationOnce(async () => {
        await renewal;
        return { data: { ...remote, launch_id: "next" } };
      });
    const { resultRef } = renderPlayer("item-1");
    if (at === "window start") {
      await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
      act(() => resultRef.current?.actions.resumeFromPosition(754));
    }
    await waitForHls(resultRef);
    const video = videoEl();
    if (at === "ended" || at === "fenced zero") {
      put.mockResolvedValueOnce({ response: new Response(null, { status: 409 }) });
      setMediaState(2590, 2450);
      await act(async () => { window.dispatchEvent(new Event("pagehide")); });
      expect(put).toHaveBeenCalledOnce();
      put.mockClear();
    }
    setMediaState(2590, at === "credits" ? 2480 : at === "ended" ? 2590 : 0);
    Object.defineProperty(video, "paused", { configurable: true, value: true });
    Object.defineProperty(video, "ended", { configurable: true, value: at === "ended" });
    act(() => resultRef.current?.actions.togglePlay());
    fireEvent.play(video);
    await act(async () => { resolveRenewal(); });
    put.mockResolvedValueOnce({
      response: new Response(),
      data: { ...snapshot({ ...mockPlaybackState, position_seconds: 160 }, 3), outcome: "applied" },
    }).mockResolvedValue({
      response: new Response(),
      data: { ...remote, revision: 4, outcome: "applied" },
    });
    setMediaState(2590, at === "credits" ? 2500 : 160);
    await act(async () => { window.dispatchEvent(new Event("pagehide")); });
    if (at === "credits" || at === "window start") {
      expect(put).not.toHaveBeenCalled();
      return;
    }
    expect(put).toHaveBeenCalledWith("item-1", expect.objectContaining({
      intent: "replay", base_revision: 2, launch_id: "next", position_seconds: 160,
    }), { keepalive: true });
    setMediaState(2590, 2500);
    await act(async () => { window.dispatchEvent(new Event("pagehide")); });
    expect(put).toHaveBeenLastCalledWith("item-1", expect.objectContaining({
      intent: "progress", base_revision: 3, position_seconds: 2500,
    }), { keepalive: true });
  });

  it("keeps an anchored HLS end behind a delayed checkpoint through pause and pagehide", async () => {
    const api = setupApi();
    const start = snapshot({ ...mockPlaybackState, position_seconds: 2000 }, 1);
    api("playback.items.playback_sync.post").mockResolvedValue({ data: start });
    let release = () => {};
    const held = new Promise<void>(resolve => { release = resolve; });
    const put = api("playback.items.playback_sync.put");
    put.mockImplementationOnce(async () => {
      await held;
      return { data: { ...snapshot({ ...mockPlaybackState, position_seconds: 2300 }, 2), outcome: "applied" }, response: new Response() };
    }).mockResolvedValueOnce({
      data: { ...snapshot({ ...mockPlaybackState, position_seconds: 2590, completed: true }, 3), outcome: "applied" },
      response: new Response(),
    });
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    act(() => resultRef.current?.actions.resumeFromPosition(2000));
    await waitForHls(resultRef);
    const video = videoEl();
    fireEvent.play(video);
    setMediaState(590, 300);
    fireEvent.pause(video);
    expect(put).toHaveBeenCalledWith("item-1", expect.objectContaining({ position_seconds: 2300 }), { keepalive: true });
    fireEvent.play(video);
    setMediaState(590, 540);
    fireEvent.ended(video);
    fireEvent.pause(video);
    act(() => { window.dispatchEvent(new Event("pagehide")); });
    expect(put).toHaveBeenCalledOnce();
    await act(async () => { release(); });
    expect(put).toHaveBeenCalledTimes(2);
    expect(put).toHaveBeenLastCalledWith("item-1", expect.objectContaining({
      intent: "progress", position_seconds: 2590, duration_seconds: 2590, base_revision: 2,
    }), { keepalive: true });
  });

  it.each(["hls", "remux"])("plays an ended %s window from content zero before saving replay", async (mode) => {
    const api = setupApi();
    if (mode === "remux") {
      vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((probe) =>
        probe.startsWith("video/mp4") ? "maybe" : "",
      );
      vi.stubGlobal("fetch", vi.fn().mockResolvedValue(
        new Response(null, { headers: { "accept-ranges": "bytes" } }),
      ));
    }
    const start = snapshot({ ...mockPlaybackState, position_seconds: 2450 }, 1);
    const done = snapshot({ ...mockPlaybackState, position_seconds: 2590, completed: true }, 2);
    api("playback.items.playback_sync.post")
      .mockResolvedValueOnce({ data: { ...start, launch_id: "first" } })
      .mockResolvedValue({ data: { ...done, launch_id: "next" } });
    const put = api("playback.items.playback_sync.put");
    put.mockResolvedValueOnce({ response: new Response(), data: { ...done, outcome: "applied" } });
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.resumeOpen).toBe(true));
    act(() => resultRef.current?.actions.resumeFromPosition(2450));
    const video = videoEl();
    if (mode === "hls") {
      await waitForHls(resultRef);
    } else {
      await waitFor(() => expect(video.src).toContain("start_seconds=2450"));
      await waitFor(() => expect(resultRef.current?.seekingDisabled).toBe(false), { timeout: 3000 });
      fireEvent.canPlay(video);
    }
    setMediaState(140, 0);
    fireEvent.play(video);
    setMediaState(140, 140);
    Object.defineProperty(video, "paused", { configurable: true, value: true });
    Object.defineProperty(video, "ended", { configurable: true, value: true });
    await act(async () => { fireEvent.ended(video); });
    expect(put).toHaveBeenCalledOnce();
    playSpy.mockClear();
    await act(async () => { resultRef.current?.actions.togglePlay(); });
    await waitFor(() => expect(resultRef.current?.sessionStart).toBe(0));
    Object.defineProperty(video, "ended", { configurable: true, value: false });
    setMediaState(2590, 0);
    if (mode === "remux") fireEvent.canPlay(video);
    await waitFor(() => expect(playSpy).toHaveBeenCalledOnce());
    fireEvent.play(video);
    setMediaState(2590, 20);
    await act(async () => { fireEvent.pause(video); });
    expect(put).toHaveBeenLastCalledWith("item-1", expect.objectContaining({
      intent: "replay", position_seconds: 20, launch_id: "next", base_revision: 2,
    }), { keepalive: true });
  });

  it("renews only on manual Play without reminting the stream or seeking", async () => {
    const api = setupApi();
    const launch = api("playback.items.playback_sync.post");
    launch.mockResolvedValueOnce({ data: { ...snapshot(), launch_id: "first" } })
      .mockResolvedValue({ data: { ...snapshot(mockPlaybackState), launch_id: "next" } });
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    setMediaState(2590, 340);
    fireEvent.play(videoEl());
    fireEvent.waiting(videoEl());
    fireEvent.playing(videoEl());
    act(() => { window.dispatchEvent(new Event("online")); });
    expect(launch).toHaveBeenCalledOnce();
    fireEvent.pause(videoEl());
    Object.defineProperty(videoEl(), "paused", { configurable: true, value: true });
    await act(async () => { resultRef.current?.actions.togglePlay(); });
    expect(launch).toHaveBeenCalledTimes(2);
    expect(videoEl().currentTime).toBe(340);
    expect(api("streaming.items.hls.get")).toHaveBeenCalledOnce();
    expect(resultRef.current?.state.resumeOpen).toBe(false);
  });

  it("saves the position on the playing → paused transition in content time", async () => {
    const api = setupApi();
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState), error: undefined });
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
      expect(api("playback.items.playback_sync.put")).toHaveBeenCalledWith("item-1", {
        base_revision: 1, expected_viewer: "viewer", intent: "progress", mutation_id: expect.any(String),
        position_seconds: 854,
        duration_seconds: 2_590,
      }, { keepalive: true });
    });
    expect(resultRef.current?.state.playing).toBe(false);
  });

  it("blocks transport and saves when another account answers discovery", async () => {
    const api = setupApi();
    api("playback.items.playback_sync.post").mockResolvedValue({ data: { ...snapshot(), viewer_id: "other" } });
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(api("playback.items.playback_sync.post")).toHaveBeenCalled());
    await waitFor(() => expect(resultRef.current?.state.loading).toBe(false));
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
    setMediaState(120, 42);
    act(() => { window.dispatchEvent(new Event("pagehide")); });
    expect(api("playback.items.playback_sync.put")).not.toHaveBeenCalled();
    expect(api("playback.items.playback_state.put")).not.toHaveBeenCalled();
  });

  it("shows failed progress saves inside fullscreen and keeps one warning on exit", async () => {
    const api = setupApi();
    api("playback.items.playback_sync.put").mockResolvedValue({ response: new Response(null, { status: 503 }) });
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    const stage = screen.getByTestId("player-stage");
    const original = Object.getOwnPropertyDescriptor(document, "fullscreenElement");
    try {
      Object.defineProperty(document, "fullscreenElement", { configurable: true, value: stage });
      fireEvent(document, new Event("fullscreenchange"));
      fireEvent.play(videoEl());
      setMediaState(120, 42);
      fireEvent.pause(videoEl());
      expect(await within(stage).findByText(strings.player.syncFailed)).toBeVisible();
      expect(screen.getAllByText(strings.player.syncFailed)).toHaveLength(1);
    } finally {
      if (original) Object.defineProperty(document, "fullscreenElement", original);
      else Reflect.deleteProperty(document, "fullscreenElement");
      fireEvent(document, new Event("fullscreenchange"));
    }
    expect(within(stage).queryByText(strings.player.syncFailed)).toBeNull();
    expect(screen.getAllByText(strings.player.syncFailed)).toHaveLength(1);
  });

  it("requires manual discovery retry before mint and binds late pagehide to the original viewer", async () => {
    const api = setupApi();
    api("playback.items.playback_sync.post").mockRejectedValueOnce(new TypeError("offline"));
    api("playback.items.playback_sync.put").mockResolvedValue({ response: new Response(null, { status: 409 }) });
    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.videoError).toBeTruthy());
    window.dispatchEvent(new Event("online"));
    expect(api("playback.items.playback_sync.post")).toHaveBeenCalledOnce();
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
    act(() => resultRef.current?.actions.dismissError());
    await waitForHls(resultRef);
    expect(api("playback.items.playback_sync.post")).toHaveBeenCalledTimes(2);
    expect(api("streaming.items.hls.get")).toHaveBeenCalledWith("item-1", expect.objectContaining({ playback_sync: true }));
    setMediaState(120, 42);
    await act(async () => { window.dispatchEvent(new Event("pagehide")); });
    act(() => { window.dispatchEvent(new Event("pagehide")); });
    expect(api("playback.items.playback_sync.put")).toHaveBeenCalledTimes(1);
    expect(api("playback.items.playback_sync.put")).toHaveBeenCalledWith("item-1",
      expect.objectContaining({ expected_viewer: "viewer", base_revision: 0 }), { keepalive: true });
    expect(api("playback.items.playback_state.put")).not.toHaveBeenCalled();
  });

  it.each([[0, 0], [0, 100], [100, 100]])("never resumes an anchor at %s/%s", async (position, duration) => {
    const api = setupApi();
    api("playback.items.playback_sync.post").mockResolvedValue({
      data: snapshot({ ...mockPlaybackState, position_seconds: position, duration_seconds: duration }),
    });
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    expect(resultRef.current?.state.resumeOpen).toBe(false);
    expect(api("streaming.items.hls.get")).toHaveBeenCalledWith("item-1", expect.objectContaining({ start_seconds: 0 }));
  });

  it.each(["seek", "seekExact"] as const)("ignores trailing end/pause saves but accepts a deliberate same-item restart via %s", async (action) => {
    const api = setupApi();
    const put = api("playback.items.playback_sync.put");
    put.mockResolvedValue({
      data: { ...snapshot({ ...mockPlaybackState, completed: true }), outcome: "applied" },
      response: new Response(),
    });
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    setMediaState(2590, 2580);
    fireEvent.play(videoEl());
    await act(async () => { fireEvent.ended(videoEl()); });
    fireEvent.pause(videoEl());
    act(() => { window.dispatchEvent(new Event("pagehide")); });
    expect(put).toHaveBeenCalledTimes(1);
    act(() => { resultRef.current?.actions[action](0); });
    fireEvent.play(videoEl());
    setMediaState(2590, 310);
    fireEvent.pause(videoEl());
    await waitFor(() => expect(put).toHaveBeenCalledWith("item-1",
      expect.objectContaining({ intent: "replay", base_revision: 1, position_seconds: 310 }), { keepalive: true }));
  });

  it.each([false, true])("does not count nonzero HLS window play as replay (held end: %s)", async (delayed) => {
    const api = setupApi();
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const put = api("playback.items.playback_sync.put");
    put.mockImplementation(async () => {
      if (delayed) await held;
      return { data: { ...snapshot({ ...mockPlaybackState, completed: true }), outcome: "applied" }, response: new Response() };
    });
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    setMediaState(2590, 2580);
    fireEvent.play(videoEl());
    await act(async () => { fireEvent.ended(videoEl()); });
    fireEvent.pause(videoEl());
    setMediaState(120, 0);
    act(() => { resultRef.current?.actions.seek(2490); });
    await waitFor(() => expect(resultRef.current?.sessionStart).toBe(2490));
    setMediaState(100, 0);
    fireEvent.keyDown(window, { key: " " });
    fireEvent.play(videoEl());
    setMediaState(100, 100);
    await act(async () => { fireEvent.ended(videoEl()); release(); });
    expect(put).toHaveBeenCalledOnce();
  });

  it("retries a closed item's immutable save on reconnect", async () => {
    const api = setupApi();
    const put = api("playback.items.playback_sync.put");
    put.mockRejectedValueOnce(new TypeError()).mockRejectedValueOnce(new TypeError())
      .mockResolvedValue({ data: { ...snapshot(mockPlaybackState), outcome: "duplicate" }, response: new Response() });
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    setMediaState(120, 90);
    await act(async () => { resultRef.current?.actions.leave(); });
    expect(put).toHaveBeenCalledTimes(2);
    await act(async () => { window.dispatchEvent(new Event("online")); });
    expect(put).toHaveBeenCalledTimes(3);
    expect(put.mock.calls[2]).toEqual(put.mock.calls[0]);
  });

  it.each(["lost", "success", "retired", "still offline"])("latches online during a closed item's held retry: %s", async (outcome) => {
    const api = setupApi();
    const put = api("playback.items.playback_sync.put");
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const ack = { data: { ...snapshot(mockPlaybackState), outcome: "duplicate" }, response: new Response() };
    put.mockRejectedValueOnce(new TypeError("offline")).mockImplementationOnce(async () => {
      await held;
      if (outcome !== "success") throw new TypeError("lost ack");
      return ack;
    });
    if (outcome === "still offline") put.mockRejectedValue(new TypeError("offline"));
    else put.mockResolvedValue(ack);
    const { resultRef, unmount } = renderPlayer("item-1");
    await waitForHls(resultRef);
    setMediaState(120, 90);
    await act(async () => { resultRef.current?.actions.leave(); });
    expect(put).toHaveBeenCalledTimes(2);
    const original = structuredClone(put.mock.calls[0]);
    act(() => {
      window.dispatchEvent(new Event("online"));
      window.dispatchEvent(new Event("online"));
    });
    expect(put).toHaveBeenCalledTimes(2);
    if (outcome === "retired") unmount();
    await act(async () => { release(); });
    expect(put).toHaveBeenCalledTimes(outcome === "lost" || outcome === "still offline" ? 3 : 2);
    for (const call of put.mock.calls) expect(call).toEqual(original);
  });

  it("offers localized recovery instead of rediscovering over an ambiguous save", async () => {
    const api = setupApi();
    const put = api("playback.items.playback_sync.put");
    put.mockRejectedValue(new TypeError("offline"));
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    setMediaState(120, 90);
    await act(async () => { resultRef.current?.actions.leave(); });
    act(() => { resultRef.current?.actions.open("item-1"); });
    await waitFor(() => expect(resultRef.current?.state.videoError).toBe(strings.player.syncPending));
    expect(api("playback.items.playback_sync.post")).toHaveBeenCalledOnce();
    put.mockResolvedValue({ data: { ...snapshot(null, 2), outcome: "conflict" }, response: new Response() });
    act(() => { resultRef.current?.actions.dismissError(); });
    await waitForHls(resultRef);
    expect(put.mock.calls.at(-1)).toEqual(put.mock.calls[0]);
    expect(api("playback.items.playback_sync.post")).toHaveBeenCalledTimes(2);
  });

  it.each(["applied", "conflict"])("orders reopen discovery after close %s", async (outcome) => {
    const api = setupApi();
    const get = api("playback.items.playback_sync.post");
    const put = api("playback.items.playback_sync.put");
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    put.mockImplementationOnce(async () => {
      await held;
      const current = outcome === "conflict" ? snapshot(null, 2) : snapshot(mockPlaybackState);
      get.mockResolvedValue({ data: current });
      return { data: { ...current, outcome }, response: new Response() };
    });
    const { resultRef } = renderPlayer("item-1");
    await waitForHls(resultRef);
    setMediaState(2590, 754);
    act(() => { resultRef.current?.actions.leave(); });
    await act(async () => { resultRef.current?.actions.open("item-1"); });
    expect(get).toHaveBeenCalledOnce();
    release();
    await waitFor(() => expect(get).toHaveBeenCalledTimes(2));
    if (outcome === "conflict") await waitForHls(resultRef);
    else await waitFor(() => expect(resultRef.current?.resumePosition).toBe(754));
    expect(put).toHaveBeenCalledOnce();
  });

  it("saves the position on unmount", async () => {
    const api = setupApi();
    const { resultRef, unmount } = renderPlayer("item-1");
    await waitForHls(resultRef);

    setMediaState(120, 42);
    unmount();

    await waitFor(() => {
      expect(api("playback.items.playback_sync.put")).toHaveBeenCalledWith(
        "item-1",
        {
          base_revision: 0, expected_viewer: "viewer", intent: "progress", mutation_id: expect.any(String),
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
    const getById = api("subtitles.items.subtitles.getById.get");
    getById.mockClear();

    const { resultRef } = renderPlayer("item-1");
    await waitFor(() => expect(resultRef.current?.state.subtitle).toBe("sub-default"));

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
    expect(scrim().className).toContain("opacity-100");

    // Playing and undisturbed the chrome auto-hides, so the scrim must too. The
    // element's listeners are wired by the attach, so drive it after.
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
    fireEvent(videoEl(), new Event("play"));
    await waitFor(() => expect(resultRef.current?.state.playing).toBe(true));
    expect(scrim().className).toContain("opacity-0");

    const stage = document.querySelector('[data-testid="player-stage"]');
    if (!stage) throw new Error("no player stage rendered");
    fireEvent.mouseMove(stage);
    await waitFor(() => expect(scrim().className).toContain("opacity-100"));
  });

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
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState), error: undefined });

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
    api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot(mockPlaybackState), error: undefined });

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
