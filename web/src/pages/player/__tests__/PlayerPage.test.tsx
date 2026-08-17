import { describe, expect, it, vi, beforeEach } from "vitest";
import { createClientMocksFromRef, createClientMockShape } from "@/test/mocks/client";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { PlayerPage } from "@/pages/player/PlayerPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];

interface MockHlsInstance {
  loadSource: ReturnType<typeof vi.fn>;
  attachMedia: ReturnType<typeof vi.fn>;
  emit: (event: string, data?: unknown) => void;
  currentLevel: number;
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

// The server transcodes lazily — the page shows a warm-up state until the
// master playlist exists. Resolve immediately by default; the warm-up test
// overrides the mock to hold the stream in its starting state.
vi.mock("@/lib/hls-manifest", () => ({
  waitForManifestReady: vi.fn(async () => true),
}));

import { waitForManifestReady } from "@/lib/hls-manifest";

function mockItem(overrides: Partial<ItemResponse> = {}): ItemResponse {
  return {
    id: "item-1",
    library_id: "lib-1",
    path: "/media/tv/s1/ep1.mkv",
    size: 1_000,
    mtime: 1_700_000_000,
    created_at: 1_700_000_000,
    updated_at: 1_700_000_000,
    title: "Reload",
    favorited: false,
    has_overrides: false,
    cast: [],
    crew: [],
    genres: [],
    season_id: "season-1",
    episode_number: 4,
    ...overrides,
  };
}

function setupMocks(overrides?: { item?: Partial<ItemResponse> }) {
  const api = createClientMocksFromRef(clientRef);
  api("items.getById.get").mockResolvedValue({
    data: mockItem(overrides?.item),
    error: undefined,
  });
  api("shows.seasons.getById.get").mockResolvedValue({
    data: { season: { id: "season-1", season_number: 3, show_id: "show-1", created_at: 0, updated_at: 0 }, show: { id: "show-1", title: "Example Title" } },
    error: undefined,
  });
  api("streaming.items.hls.get").mockResolvedValue({
    data: { session_id: "sess-1", master_playlist_url: "/api/v1/hls/sess-1/master.m3u8", active_tiers: ["1080p"] },
    error: undefined,
  });
  api("streaming.hls.deleteById.delete").mockResolvedValue({ data: undefined, error: undefined });
  api("subtitles.items.subtitles.get").mockResolvedValue({ data: [], error: undefined });
  api("items.trickplay.get").mockResolvedValue({ data: undefined, error: { code: "not_found", message: "no trickplay" } });
  api("items.technical_info.get").mockResolvedValue({
    data: { audio_tracks: [], subtitle_tracks: [], summary: null },
    error: undefined,
  });
  api("playback.items.next_up.get").mockResolvedValue({ data: undefined, error: undefined });
  api("playback.items.playback_state.get").mockResolvedValue({ data: undefined, error: { code: "not_found", message: "no row" } });
  api("playback.items.playback_state.put").mockResolvedValue({ data: undefined, error: undefined });
  return api;
}

function renderPlayerPage(itemId = "item-1") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const playerRoute = createRoute({
    getParentRoute: () => authGuardRoute,
    path: "/player/$id",
    component: PlayerPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([playerRoute])]),
    history: createMemoryHistory({ initialEntries: [`/player/${itemId}`] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

function videoEl(): HTMLVideoElement {
  const video = document.querySelector("video");
  if (!video) throw new Error("no video element rendered");
  return video;
}

describe("PlayerPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    hlsMockRef.current = null;
    vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
  });

  it("renders the video element and streams the HLS session", async () => {
    setupMocks();
    renderPlayerPage();

    await waitFor(() => expect(document.querySelector("video")).toBeInTheDocument());
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());
    expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/sess-1/master.m3u8");
    expect(hlsMockRef.current?.attachMedia).toHaveBeenCalledWith(videoEl());
  });

  it("shows the buffering state while the stream loads", async () => {
    const api = setupMocks();
    api("items.getById.get").mockReturnValue(new Promise(() => {}));

    renderPlayerPage();
    expect(await screen.findByText(strings.player.buffering)).toBeInTheDocument();
  });

  it("shows the starting-stream state while the server warms up the transcode", async () => {
    setupMocks();
    // Hold the manifest poll open: the server is still encoding the first
    // segment (software transcodes can take tens of seconds).
    vi.mocked(waitForManifestReady).mockReturnValueOnce(new Promise<boolean>(() => {}));

    renderPlayerPage();
    expect(await screen.findByText(strings.player.startingStream)).toBeInTheDocument();
    // Not a failure — the session just isn't ready yet.
    expect(screen.queryByText(strings.player.streamTimeout)).not.toBeInTheDocument();
  });

  it("shows the failure overlay with a working retry when the HLS session fails", async () => {
    const api = setupMocks();
    api("streaming.items.hls.get").mockResolvedValue({
      data: undefined,
      error: { code: "stream_error", message: "failed" },
    });

    renderPlayerPage();
    // The HLS query retries once with a 1s backoff before surfacing isError.
    expect(await screen.findByText(strings.player.hlsSessionFailed, {}, { timeout: 4_000 })).toBeInTheDocument();

    api("streaming.items.hls.get").mockResolvedValue({
      data: { session_id: "sess-2", master_playlist_url: "/api/v1/hls/sess-2/master.m3u8", active_tiers: ["1080p"] },
      error: undefined,
    });
    fireEvent.click(screen.getByRole("button", { name: strings.player.retry }));

    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/sess-2/master.m3u8"), { timeout: 4_000 });
  });

  it("shows the top bar title with the episode label from the season fetch", async () => {
    setupMocks();
    renderPlayerPage();

    expect(await screen.findByRole("heading", { name: "Reload • S3E4" })).toBeInTheDocument();
  });

  it("offers to resume from a saved position and resumes on choice", async () => {
    const api = setupMocks();
    api("playback.items.playback_state.get").mockResolvedValue({
      data: { media_item_id: "item-1", position_seconds: 754, duration_seconds: 2_590, completed: false, updated_at: 0 },
      error: undefined,
    });

    renderPlayerPage();
    expect(await screen.findByText(strings.player.resumeTitle)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.player.resumeFrom("12:34") }));
    expect(videoEl().currentTime).toBe(754);
    await waitFor(() => expect(HTMLMediaElement.prototype.play).toHaveBeenCalled());
  });

  it("dismissing the resume dialog starts from the beginning", async () => {
    const api = setupMocks();
    api("playback.items.playback_state.get").mockResolvedValue({
      data: { media_item_id: "item-1", position_seconds: 754, duration_seconds: 2_590, completed: false, updated_at: 0 },
      error: undefined,
    });

    renderPlayerPage();
    await screen.findByText(strings.player.resumeTitle);

    // Escape dismisses the dialog (design 07 P7.2: dismiss = start over).
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    await waitFor(() => expect(videoEl().currentTime).toBe(0));
  });

  it("shows the next-up card on ended and plays the next episode on choice", async () => {
    const api = setupMocks();
    api("playback.items.next_up.get").mockResolvedValue({
      data: mockItem({ id: "item-2", title: "Example Title", season_id: "season-1", episode_number: 5 }),
      error: undefined,
    });
    api("shows.seasons.getById.get").mockResolvedValue({
      data: { season: { id: "season-1", season_number: 3, show_id: "show-1", created_at: 0, updated_at: 0 }, show: { id: "show-1", title: "Example Title" } },
      error: undefined,
    });

    renderPlayerPage();
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());

    Object.defineProperty(videoEl(), "duration", { value: 2_590, configurable: true });
    fireEvent(videoEl(), new Event("durationchange"));
    fireEvent(videoEl(), new Event("ended"));

    expect(await screen.findByText(strings.player.upNext)).toBeInTheDocument();
    // The bottom-controls toggle also reads "Play" while paused — the card's
    // button is the last match in the DOM.
    const playButtons = screen.getAllByRole("button", { name: strings.detail.play });
    fireEvent.click(playButtons[playButtons.length - 1]);

    await waitFor(() => expect(api("items.getById.get")).toHaveBeenCalledWith("item-2"));
  });

  it("does not show the next-up card when there is no next episode", async () => {
    setupMocks();
    renderPlayerPage();
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());

    Object.defineProperty(videoEl(), "duration", { value: 2_590, configurable: true });
    fireEvent(videoEl(), new Event("durationchange"));
    fireEvent(videoEl(), new Event("ended"));

    await waitFor(() => expect(screen.queryByText(strings.player.upNext)).not.toBeInTheDocument());
  });

  it("lists the parsed quality tiers and the subtitle tracks in the settings panel", async () => {
    const api = setupMocks();
    api("subtitles.items.subtitles.get").mockResolvedValue({
      data: [
        { id: "sub-1", media_item_id: "item-1", language: "en", format: "vtt", source: "embedded", forced: false, is_default: true, created_at: 0, updated_at: 0 },
        { id: "sub-2", media_item_id: "item-1", language: "fr", format: "vtt", source: "external", forced: true, is_default: false, created_at: 0, updated_at: 0 },
      ],
      error: undefined,
    });

    renderPlayerPage();
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());
    hlsMockRef.current?.emit("hlsLevelsUpdated", {
      levels: [
        { height: 1080, bitrate: 5_000_000, name: "" },
        { height: 720, bitrate: 2_800_000, name: "" },
      ],
    });

    fireEvent.click(screen.getByRole("button", { name: strings.player.settings }));
    expect(await screen.findByText("1080p")).toBeInTheDocument();
    expect(screen.getByText("720p")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("tab", { name: strings.player.subtitles }));
    expect(screen.getByText("en")).toBeInTheDocument();
    expect(screen.getByText("fr")).toBeInTheDocument();
    expect(screen.getByText(strings.player.forced)).toBeInTheDocument();
  });

  it("toggles playback with the spacebar and fullscreens on double-click", async () => {
    setupMocks();
    renderPlayerPage();
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());

    // jsdom never flips `paused` on the synthetic play event — drive both the
    // event (hook state) and the property (togglePlay's branch) to "playing".
    Object.defineProperty(videoEl(), "paused", { value: false, configurable: true });
    fireEvent(videoEl(), new Event("play"));

    const requestFullscreen = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(Element.prototype, "requestFullscreen", { value: requestFullscreen, configurable: true });
    fireEvent.doubleClick(videoEl());
    expect(requestFullscreen).toHaveBeenCalled();

    fireEvent.keyDown(window, { key: " " });
    expect(HTMLMediaElement.prototype.pause).toHaveBeenCalled();
  });
});
