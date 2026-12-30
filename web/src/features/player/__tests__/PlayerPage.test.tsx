import { snapshot } from "./playback-snapshot";
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createClientMocksFromRef, createClientMockShape } from "@/test/mocks/client";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { AlbumPage } from "@/features/music/AlbumPage";
import { ArtistPage } from "@/features/music/ArtistPage";
import { apiOk } from "@/test/api";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { PlayerPage } from "@/features/player/PlayerPage";
import { PlayerProvider } from "@/features/player/PlayerProvider";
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

// Transcoding is lazy — the page warms up until the master playlist exists.
// Default to ready; the warm-up test overrides this to hold the stream.
vi.mock("@/features/player/lib/hls-manifest", () => ({
  waitForManifestReady: vi.fn(async () => true),
}));

import { waitForManifestReady } from "@/features/player/lib/hls-manifest";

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
    needs_review: false,
    art_chain_resolved: false,
    cast: [],
    crew: [],
    trailers: [],
    companies: [],
    genres: [],
    season_id: "season-1",
    episode_number: 4,
    ...overrides,
  };
}

function mockHlsSession(overrides: Partial<components["schemas"]["HlsSessionResponse"]> = {}) {
  return {
    session_id: "sess-1",
    master_playlist_url: "/api/v1/hls/sess-1/master.m3u8",
    active_tiers: ["1080p"],
    duration_seconds: 2_590,
    start_seconds: 0,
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
  api("streaming.items.hls.get").mockResolvedValue({ data: mockHlsSession(), error: undefined });
  api("streaming.hls.deleteById.delete").mockResolvedValue({ data: undefined, error: undefined });
  // The subtitle layer fetches the selected track's WebVTT as text.
  api("subtitles.items.subtitles.getById.get").mockResolvedValue({
    data: "WEBVTT\n\n00:00:00.000 --> 00:00:10.000\nHello",
    error: undefined,
  });
  api("subtitles.items.subtitles.get").mockResolvedValue({ data: [], error: undefined });
  api("items.trickplay.get").mockResolvedValue({ data: undefined, error: { code: "not_found", message: "no trickplay" } });
  api("items.technical_info.get").mockResolvedValue({
    data: {
      probe_state: "ok",
      probe_attempts: 0,
      audio_tracks: [],
      subtitle_tracks: [],
      // jsdom's canPlayType returns "" → not directly playable → HLS path.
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
  api("playback.items.next_up.get").mockResolvedValue({ data: undefined, error: undefined });
  api("playback.items.previous_episode.get").mockResolvedValue({ response: new Response(null, { status: 204 }) });
  api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot() });
  api("playback.items.playback_sync.put").mockResolvedValue({ data: undefined, error: undefined });
  return api;
}

function renderPlayerPage(itemId = "item-1", initialPath = `/player/${itemId}`) {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({
    getParentRoute: () => rootRoute,
    id: "auth-guard",
    // The real layout wraps the auth-guard outlet in the player provider.
    component: () => (
      <PlayerProvider viewerId="viewer">
        <Outlet />
      </PlayerProvider>
    ),
  });
  const playerRoute = createRoute({
    getParentRoute: () => authGuardRoute,
    path: "/player/$id",
    component: PlayerPage,
  });
  const shell = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const artist = createRoute({ getParentRoute: () => shell, path: "/artist/$id", component: ArtistPage });
  const album = createRoute({ getParentRoute: () => shell, path: "/album/$id", component: AlbumPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([playerRoute, shell.addChildren([artist, album])])]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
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

  it("opens an artist without fetching Home, toggles the album track and advances on ended", async () => {
    const api = setupMocks();
    const artist = { id: "artist", name: "Coastlines" };
    const album = { id: "album", title: "Harbor" };
    const items = ["Dawn", "Dusk"].map((title) =>
      mockItem({ id: title, title, album_id: album.id, season_id: null, episode_number: null }),
    );
    api("music.artists.getById.get").mockResolvedValue(apiOk({ artist, albums: [album] }));
    api("music.albums.getById.get").mockResolvedValue(apiOk({ artist, album }));
    api("music.albums.items.get").mockResolvedValue(apiOk({ items, total: 2, offset: 0 }));
    api("items.getById.get").mockImplementation(async (id: string) => apiOk(items.find((item) => item.id === id)));
    renderPlayerPage(undefined, "/artist/artist");
    fireEvent.click(await screen.findByRole("link", { name: "Harbor" }));
    expect(api("home.list.get")).not.toHaveBeenCalled();
    fireEvent.click(await screen.findByRole("button", { name: "Play Dawn" }));
    const transport = within(await screen.findByRole("complementary", { name: strings.music.player }));
    expect(await transport.findByText("Dawn")).toBeInTheDocument();
    fireEvent.play(videoEl());
    const track = within(screen.getByRole("list"));
    const pause = await track.findByRole("button", { name: strings.player.pause });
    vi.mocked(HTMLMediaElement.prototype.pause).mockClear();
    Object.defineProperty(videoEl(), "paused", { configurable: true, value: false });
    fireEvent.click(pause);
    expect(HTMLMediaElement.prototype.pause).toHaveBeenCalled();
    expect(api("music.albums.items.get")).toHaveBeenCalledTimes(2);
    fireEvent.ended(videoEl());
    expect(await transport.findByText("Dusk")).toBeInTheDocument();
    expect(transport.getByRole("button", { name: strings.music.next })).toBeDisabled();
    fireEvent.ended(videoEl());
    expect(transport.getByText("Dusk")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Harbor" })).toBeInTheDocument();
  });

  it("renders the video element and streams the HLS session", async () => {
    setupMocks();
    renderPlayerPage();

    await waitFor(() => expect(document.querySelector("video")).toBeInTheDocument());
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());
    expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/sess-1/master.m3u8");
    expect(hlsMockRef.current?.attachMedia).toHaveBeenCalledWith(videoEl());
  });

  it("shows the branded buffering loader while the stream loads", async () => {
    const api = setupMocks();
    api("items.getById.get").mockReturnValue(new Promise(() => {}));

    renderPlayerPage();
    const status = await screen.findByRole("status");
    expect(status).toHaveAttribute("aria-label", strings.player.buffering);
    expect(screen.queryByText(strings.player.buffering)).not.toBeInTheDocument();
  });

  it("keeps the branded loader while the server warms up the transcode", async () => {
    setupMocks();
    // Hold the manifest poll open: software transcodes can take tens of seconds.
    vi.mocked(waitForManifestReady).mockReturnValueOnce(new Promise<boolean>(() => {}));

    renderPlayerPage();
    // Consume the one-shot poll mock so it can't leak into the next test.
    await waitFor(() => expect(waitForManifestReady).toHaveBeenCalled());
    expect(await screen.findByRole("status")).toBeInTheDocument();
    // Still warming up — neither "starting stream" copy nor a failure.
    expect(screen.queryByText(strings.player.startingStream)).not.toBeInTheDocument();
    expect(screen.queryByText(strings.player.streamTimeout)).not.toBeInTheDocument();
  });

  it("retries failed discovery from the full-size player without a legacy mint", async () => {
    const api = setupMocks();
    const discovery = api("playback.items.playback_sync.post");
    discovery.mockRejectedValue(new TypeError("offline"));
    renderPlayerPage();
    const retry = await screen.findByRole("button", { name: strings.player.retry });
    expect(discovery).toHaveBeenCalledOnce();
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
    discovery.mockResolvedValue({ data: snapshot() });
    fireEvent.click(retry);
    await waitFor(() => expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
      "item-1", expect.objectContaining({ playback_sync: true }),
    ));
    expect(discovery).toHaveBeenCalledTimes(2);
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
      data: mockHlsSession({ session_id: "sess-2", master_playlist_url: "/api/v1/hls/sess-2/master.m3u8" }),
      error: undefined,
    });
    fireEvent.click(screen.getByRole("button", { name: strings.player.retry }));

    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/sess-2/master.m3u8"), { timeout: 4_000 });
  });

  it("shows the top bar title with the show and the episode label from the season fetch", async () => {
    setupMocks();
    renderPlayerPage();

    // Episodes lead with the show and season/episode, never a bare title.
    expect(await screen.findByRole("heading", { name: "Example Title (S3E4): Reload" })).toBeInTheDocument();
  });

  it("offers to resume from a saved position and resumes on choice", async () => {
    const api = setupMocks();
    api("playback.items.playback_sync.post").mockResolvedValue({
      data: snapshot({ media_item_id: "item-1", position_seconds: 754, duration_seconds: 2_590, completed: false, updated_at: 0 }),
      error: undefined,
    });

    renderPlayerPage();
    expect(await screen.findByText(strings.player.resumeTitle)).toBeInTheDocument();
    // Nothing transcodes until the choice is made.
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: strings.player.resumeFrom("12:34") }));
    // The server fast-forwards the transcode to the resume position.
    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 754 }),
      ),
    );
    await waitFor(() => expect(HTMLMediaElement.prototype.play).toHaveBeenCalled());
  });

  it("dismissing the resume dialog starts from the beginning", async () => {
    const api = setupMocks();
    api("playback.items.playback_sync.post").mockResolvedValue({
      data: snapshot({ media_item_id: "item-1", position_seconds: 754, duration_seconds: 2_590, completed: false, updated_at: 0 }),
      error: undefined,
    });

    renderPlayerPage();
    await screen.findByText(strings.player.resumeTitle);

    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 0 }),
      ),
    );
  });

  it("maps media time against the session's effective start when the server backs a near-end request off", async () => {
    const api = setupMocks();
    api("playback.items.playback_sync.post").mockResolvedValue({
      data: snapshot({ media_item_id: "item-1", position_seconds: 2_570, duration_seconds: 2_590, completed: false, updated_at: 0 }),
      error: undefined,
    });
    // A near-end request lands past the file's real video end; the server
    // clamps to 2_560 and reports that. The UI must adopt the reported anchor,
    // since that is where the played window actually starts.
    api("streaming.items.hls.get").mockResolvedValue({
      data: mockHlsSession({ start_seconds: 2_560 }),
      error: undefined,
    });

    renderPlayerPage();
    await screen.findByText(strings.player.resumeTitle);
    fireEvent.click(screen.getByRole("button", { name: strings.player.resumeFrom("42:50") }));

    // The request still carries the resume target; the server clamps it.
    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 2_570 }),
      ),
    );
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    // The counter maps off the reported start: 4 s in reads 2_564, not 2_574,
    // so a seek to the end stops at the real content end.
    const video = videoEl();
    Object.defineProperty(video, "duration", { value: 2_590, configurable: true });
    video.currentTime = 4;
    fireEvent(video, new Event("timeupdate"));

    await waitFor(() =>
      expect(screen.getByRole("slider", { name: strings.player.seek })).toHaveAttribute(
        "aria-valuenow",
        "2564",
      ),
    );
  });

  it("keeps the movie transport free of episode controls and lookups", async () => {
    const api = setupMocks({ item: { season_id: null, episode_number: null } });
    renderPlayerPage();
    await screen.findByRole("button", { name: strings.player.settings });
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());
    expect(api("playback.items.previous_episode.get")).not.toHaveBeenCalled();
    for (const name of [strings.player.previousEpisode, strings.player.nextEpisode, strings.player.episodes]) {
      expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
    }
  });

  it.each([
    [strings.player.previousEpisode, "previous"],
    [strings.player.nextEpisode, "next"],
  ])("opens %s through the normal player route before ended", async (name, id) => {
    const api = setupMocks();
    api("playback.items.previous_episode.get").mockResolvedValue(apiOk(mockItem({ id: "previous" })));
    api("playback.items.next_up.get").mockResolvedValue(apiOk(mockItem({ id: "next" })));
    renderPlayerPage();
    const button = await screen.findByRole("button", { name });
    await waitFor(() => expect(button).toBeEnabled());
    fireEvent.click(button);
    await waitFor(() => expect(api("items.getById.get")).toHaveBeenCalledWith(id));
  });

  it("hands an open episode drawer over to Next Up at media end", async () => {
    const api = setupMocks();
    api("playback.items.next_up.get").mockResolvedValue(apiOk(mockItem({ id: "next" })));
    api("shows.seasons.get").mockResolvedValue(apiOk([]));
    api("shows.seasons.items.get").mockResolvedValue(apiOk({ offset: 0, items: [], total: 0 }));
    renderPlayerPage();
    const trigger = await screen.findByRole("button", { name: strings.player.episodes });
    fireEvent.click(trigger);
    expect(await screen.findByRole("dialog", { name: strings.player.episodes })).toBeVisible();
    fireEvent(videoEl(), new Event("ended"));
    expect(await screen.findByText(strings.player.upNext)).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: strings.player.episodes })).toBeNull();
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
    // The controls toggle also reads "Play" while paused; the card's button
    // is the last match in the DOM.
    const playButtons = screen.getAllByRole("button", { name: strings.detail.play });
    fireEvent.click(playButtons[playButtons.length - 1]);

    await waitFor(() => expect(api("items.getById.get")).toHaveBeenCalledWith("item-2"));
  });

  it("advances with no card when the next-episode wait is zero", async () => {
    const api = setupMocks();
    api("playback.items.next_up.get").mockResolvedValue({
      data: mockItem({ id: "item-2", title: "Example Title", season_id: "season-1", episode_number: 5 }),
      error: undefined,
    });
    api("shows.seasons.getById.get").mockResolvedValue({
      data: { season: { id: "season-1", season_number: 3, show_id: "show-1", created_at: 0, updated_at: 0 }, show: { id: "show-1", title: "Example Title" } },
      error: undefined,
    });
    api("me.preferences.get").mockResolvedValue({
      data: {
        preferences: [
          { key: "playback.autoplay_next", value: true, source: "profile", kind: "bool", section: "playback" },
          { key: "playback.next_up_wait", value: 0, source: "profile", kind: "int", section: "playback", min: 0, max: 30 },
        ],
      },
      error: undefined,
    });

    renderPlayerPage();
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());
    await waitFor(() => expect(api("me.preferences.get")).toHaveBeenCalled());

    Object.defineProperty(videoEl(), "duration", { value: 2_590, configurable: true });
    fireEvent(videoEl(), new Event("durationchange"));
    fireEvent(videoEl(), new Event("ended"));

    await waitFor(() => expect(api("items.getById.get")).toHaveBeenCalledWith("item-2"));
    expect(screen.queryByText(strings.player.upNext)).not.toBeInTheDocument();
  });

  it("counts down the configured wait on the next-up card", async () => {
    const api = setupMocks();
    api("playback.items.next_up.get").mockResolvedValue({
      data: mockItem({ id: "item-2", title: "Example Title", season_id: "season-1", episode_number: 5 }),
      error: undefined,
    });
    api("shows.seasons.getById.get").mockResolvedValue({
      data: { season: { id: "season-1", season_number: 3, show_id: "show-1", created_at: 0, updated_at: 0 }, show: { id: "show-1", title: "Example Title" } },
      error: undefined,
    });
    api("me.preferences.get").mockResolvedValue({
      data: {
        preferences: [
          { key: "playback.autoplay_next", value: true, source: "profile", kind: "bool", section: "playback" },
          { key: "playback.next_up_wait", value: 25, source: "profile", kind: "int", section: "playback", min: 0, max: 30 },
        ],
      },
      error: undefined,
    });

    renderPlayerPage();
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());
    await waitFor(() => expect(api("me.preferences.get")).toHaveBeenCalled());

    Object.defineProperty(videoEl(), "duration", { value: 2_590, configurable: true });
    fireEvent(videoEl(), new Event("durationchange"));
    fireEvent(videoEl(), new Event("ended"));

    expect(await screen.findByText(strings.player.startingIn(25))).toBeInTheDocument();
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

  it("lists the ladder tiers and the subtitle tracks in the settings panel", async () => {
    const api = setupMocks();
    api("subtitles.items.subtitles.get").mockResolvedValue({
      data: [
        { id: "sub-1", media_item_id: "item-1", language: "en", format: "vtt", source: "embedded", forced: false, is_default: true, servable: true, burnable: false, hearing_impaired: false, created_at: 0, updated_at: 0 },
        { id: "sub-2", media_item_id: "item-1", language: "fr", format: "vtt", source: "external", forced: true, is_default: false, servable: true, burnable: false, hearing_impaired: false, created_at: 0, updated_at: 0 },
      ],
      error: undefined,
    });

    renderPlayerPage();
    // The tier list comes from the session response, not the parsed manifest.
    await waitFor(() => expect(api("streaming.items.hls.get")).toHaveBeenCalled());

    fireEvent.click(screen.getByRole("button", { name: strings.player.settings }));
    expect(await screen.findByText("1080p")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("tab", { name: strings.player.subtitles }));
    expect(screen.getByText("English")).toBeInTheDocument();
    expect(screen.getByText("French")).toBeInTheDocument();
    expect(screen.getByText(strings.player.forced)).toBeInTheDocument();
  });

  it("auto-selects a servable subtitle track and enables burnable bitmap tracks during HLS", async () => {
    const api = setupMocks();
    // A bitmap default would 422 on fetch, so the player must skip it and
    // auto-select the first servable default. Both are `is_default`, so order
    // alone would pick the bitmap without the servable-format filter.
    api("subtitles.items.subtitles.get").mockResolvedValue({
      data: [
        { id: "sub-bitmap", media_item_id: "item-1", language: "en", format: "hdmv_pgs_subtitle", source: "embedded", forced: false, is_default: true, servable: false, burnable: true, hearing_impaired: false, created_at: 0, updated_at: 0 },
        { id: "sub-srt", media_item_id: "item-1", language: "de", format: "srt", source: "external", forced: false, is_default: true, servable: true, burnable: false, hearing_impaired: false, created_at: 0, updated_at: 0 },
      ],
      error: undefined,
    });

    renderPlayerPage();
    await waitFor(() =>
      expect(api("subtitles.items.subtitles.getById.get")).toHaveBeenCalledWith(
        "item-1",
        "sub-srt",
        expect.objectContaining({ parseAs: "text" }),
      ),
    );

    fireEvent.click(screen.getByRole("button", { name: strings.player.settings }));
    fireEvent.click(await screen.findByRole("tab", { name: strings.player.subtitles }));
    expect(screen.getByText("German")).toBeInTheDocument();
    // The HLS-only bitmap track lives in the Image subtitles group and stays
    // selectable once that group is expanded.
    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitleImageGroup }));
    const bitmap = screen.getByRole("button", { name: /English/ });
    expect(bitmap).toBeEnabled();
    expect(screen.queryByText(strings.player.subtitleBurnIn)).not.toBeInTheDocument();
  });

  it("re-mints the HLS session with burn-in at the current position and swaps to the new session", async () => {
    const api = setupMocks();
    api("subtitles.items.subtitles.get").mockResolvedValue({
      data: [
        { id: "sub-bitmap", media_item_id: "item-1", language: "en", format: "hdmv_pgs_subtitle", source: "embedded", forced: false, is_default: false, servable: false, burnable: true, hearing_impaired: false, created_at: 0, updated_at: 0 },
      ],
      error: undefined,
    });
    api("streaming.items.hls.get")
      .mockResolvedValueOnce({ data: mockHlsSession(), error: undefined })
      .mockResolvedValueOnce({
        data: mockHlsSession({ session_id: "sess-burn", master_playlist_url: "/api/v1/hls/sess-burn/master.m3u8" }),
        error: undefined,
      });

    renderPlayerPage();
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());
    const video = videoEl();
    Object.defineProperty(video, "duration", { value: 2_590, configurable: true });
    video.currentTime = 42;

    fireEvent.click(screen.getByRole("button", { name: strings.player.settings }));
    fireEvent.click(await screen.findByRole("tab", { name: strings.player.subtitles }));
    fireEvent.click(screen.getByRole("button", { name: /English/ }));

    await waitFor(() =>
      expect(api("streaming.items.hls.get")).toHaveBeenLastCalledWith(
        "item-1",
        expect.objectContaining({ start_seconds: 42, subtitle_track_id: "sub-bitmap" }),
      ),
    );
    expect(api("streaming.hls.deleteById.delete")).toHaveBeenCalledWith(
      "sess-1",
      expect.objectContaining({ client_session_id: expect.any(String) }),
      expect.objectContaining({ keepalive: true }),
    );
    await waitFor(() =>
      expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/sess-burn/master.m3u8"),
    );
  });

  it("toggles playback with the spacebar and fullscreens on double-click", async () => {
    setupMocks();
    renderPlayerPage();
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());

    // jsdom never flips `paused`; drive both the event (hook state) and the
    // property (togglePlay's branch) to "playing".
    Object.defineProperty(videoEl(), "paused", { value: false, configurable: true });
    fireEvent(videoEl(), new Event("play"));

    const requestFullscreen = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(Element.prototype, "requestFullscreen", { value: requestFullscreen, configurable: true });
    fireEvent.doubleClick(videoEl());
    expect(requestFullscreen).toHaveBeenCalled();

    fireEvent.keyDown(window, { key: " " });
    expect(HTMLMediaElement.prototype.pause).toHaveBeenCalled();
  });

  it("clicking anywhere on the picture toggles playback", async () => {
    setupMocks();
    renderPlayerPage();
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());

    // The chrome is pointer-transparent, so clicks land on the video element.
    Object.defineProperty(videoEl(), "paused", { value: true, configurable: true });
    fireEvent.click(videoEl());
    await waitFor(() => expect(HTMLMediaElement.prototype.play).toHaveBeenCalled());

    Object.defineProperty(videoEl(), "paused", { value: false, configurable: true });
    fireEvent(videoEl(), new Event("play"));
    fireEvent.click(videoEl());
    expect(HTMLMediaElement.prototype.pause).toHaveBeenCalled();
  });
});
