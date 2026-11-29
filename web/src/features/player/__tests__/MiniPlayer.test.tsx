import { describe, expect, it, vi, beforeEach } from "vitest";
import { createClientMocksFromRef, createClientMockShape } from "@/test/mocks/client";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { useEffect, useRef } from "react";
import { PlayerProvider } from "@/features/player/PlayerProvider";
import { renderWithProvider } from "@/test/render-page";
import { usePlayer, type PlayerContextValue } from "@/features/player/hooks/use-player";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];

interface MockHlsInstance {
  loadSource: ReturnType<typeof vi.fn>;
  attachMedia: ReturnType<typeof vi.fn>;
  destroy: ReturnType<typeof vi.fn>;
  startLoad: ReturnType<typeof vi.fn>;
  recoverMediaError: ReturnType<typeof vi.fn>;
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
    static Events = { LEVELS_UPDATED: "hlsLevelsUpdated", LEVEL_SWITCHED: "hlsLevelSwitched", ERROR: "hlsError" };
    static ErrorTypes = { NETWORK_ERROR: "networkError", MEDIA_ERROR: "mediaError", OTHER_ERROR: "otherError" };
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

vi.mock("@/features/player/lib/hls-manifest", () => ({
  waitForManifestReady: vi.fn(async () => true),
}));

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

function setupApi() {
  const api = createClientMocksFromRef(clientRef);
  api("items.getById.get").mockResolvedValue({ data: mockItem(), error: undefined });
  api("items.technical_info.get").mockResolvedValue({
    data: {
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
  api("streaming.items.hls.get").mockResolvedValue({
    data: {
      session_id: "sess-1",
      master_playlist_url: "/api/v1/hls/sess-1/master.m3u8",
      active_tiers: ["1080p"],
      duration_seconds: 2_590,
      start_seconds: 0,
    },
    error: undefined,
  });
  api("streaming.hls.deleteById.delete").mockResolvedValue({ data: undefined, error: undefined });
  api("subtitles.items.subtitles.get").mockResolvedValue({ data: [], error: undefined });
  api("items.trickplay.get").mockResolvedValue({ data: undefined, error: { code: "not_found", message: "no trickplay" } });
  api("playback.items.next_up.get").mockResolvedValue({ data: undefined, error: undefined });
  api("playback.items.playback_state.get").mockResolvedValue({ data: undefined, error: { code: "not_found", message: "no row" } });
  api("playback.items.playback_state.put").mockResolvedValue({ data: undefined, error: undefined });
  return api;
}

/** Renders the provider with a player route, mirrors the real layout, and
 *  lets the test drive the player through the context actions. */
function renderWithPlayer() {
  const resultRef: { current: PlayerContextValue | null } = { current: null };
  function Harness() {
    const player = usePlayer();
    resultRef.current = player;
    const actionsRef = useRef(player.actions);
    useEffect(() => {
      actionsRef.current = player.actions;
    });
    useEffect(() => {
      actionsRef.current.open("item-1");
      return () => actionsRef.current.leave();
      // itemId is fixed per harness render — the effect runs once on mount.
    }, []);
    return null;
  }
  const rootRoute = createRootRoute({
    component: () => (
      <PlayerProvider>
        <Outlet />
      </PlayerProvider>
    ),
  });
  const playerRoute = createRoute({ getParentRoute: () => rootRoute, path: "/player/$id", component: Harness });
  const homeRoute = createRoute({ getParentRoute: () => rootRoute, path: "/", component: () => <p>home</p> });
  const router = createRouter({
    routeTree: rootRoute.addChildren([playerRoute, homeRoute]),
    history: createMemoryHistory({ initialEntries: ["/player/item-1"] }),
  });
  const utils = renderWithProvider(<RouterProvider router={router} />);
  return { resultRef, router, unmount: utils.unmount };
}

describe("MiniPlayer", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    hlsMockRef.current = null;
    vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
  });

  it("minimizes the whole player into a floating card with transport controls", async () => {
    setupApi();
    const { resultRef } = renderWithPlayer();
    await waitFor(() => expect(resultRef.current?.state.isHlsReady).toBe(true));

    act(() => {
      resultRef.current?.actions.enterMini();
    });

    // The card is a small overlay, not a fullscreen stage.
    const stage = document.querySelector('[data-testid="player-stage"]');
    expect(stage).not.toBeNull();
    expect(stage?.className).toContain("bottom-4");
    expect(stage?.className).not.toContain("inset-0");
    expect(resultRef.current?.state.isMini).toBe(true);
    expect(screen.getByRole("button", { name: strings.player.miniClose })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.player.miniRestore })).toBeInTheDocument();
    expect(screen.getByText("Test Movie")).toBeInTheDocument();
  });

  it("closing the mini-player ends the session and clears the player", async () => {
    const api = setupApi();
    const { resultRef } = renderWithPlayer();
    await waitFor(() => expect(resultRef.current?.state.isHlsReady).toBe(true));

    act(() => {
      resultRef.current?.actions.enterMini();
    });
    fireEvent.click(screen.getByRole("button", { name: strings.player.miniClose }));

    await waitFor(() =>
      expect(api("streaming.hls.deleteById.delete")).toHaveBeenCalledWith(
        "sess-1",
        expect.objectContaining({ client_session_id: expect.any(String) }),
        { keepalive: true },
      ),
    );
    await waitFor(() => expect(resultRef.current?.state.isMini).toBe(false));
    expect(document.querySelector('[data-testid="player-stage"]')).toBeNull();
  });

  it("restoring the mini-player navigates back to the player page", async () => {
    const api = setupApi();
    const { resultRef, router } = renderWithPlayer();
    await waitFor(() => expect(resultRef.current?.state.isHlsReady).toBe(true));

    act(() => {
      resultRef.current?.actions.enterMini();
    });
    expect(router.state.location.pathname).toBe("/");

    fireEvent.click(screen.getByRole("button", { name: strings.player.miniRestore }));

    await waitFor(() => expect(resultRef.current?.state.isMini).toBe(false));
    expect(router.state.location.pathname).toBe("/player/item-1");
    // The same session keeps playing — no fresh session request.
    expect(api("streaming.items.hls.get")).toHaveBeenCalledTimes(1);
  });
});
