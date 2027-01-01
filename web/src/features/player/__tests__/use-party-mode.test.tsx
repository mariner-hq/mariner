import { snapshot } from "./playback-snapshot";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useEffect, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { partyKeys } from "@/lib/query-keys";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import type { components } from "@/types/api";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { usePartyReady, usePartyStart } from "@/features/party/hooks/use-party-actions";
import { FakeEventSource } from "@/test/mocks/event-source";
import { makeUser } from "@/test/factories";
import { PlayerProvider } from "@/features/player/PlayerProvider";
import { usePlayer, usePlayerPosition } from "@/features/player/hooks/use-player";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

type ItemResponse = components["schemas"]["ItemResponse"];
type PartyDetail = components["schemas"]["PartyDetailResponse"];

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
    levels: unknown[] = [];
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
      for (const listener of this.listeners[event] ?? []) listener(event, data);
    }
  }
  return { default: MockHls };
});

interface MockHlsInstance {
  loadSource: ReturnType<typeof vi.fn>;
  attachMedia: ReturnType<typeof vi.fn>;
  destroy: ReturnType<typeof vi.fn>;
  emit: (event: string, data?: unknown) => void;
}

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

function seat(userId: string, name: string) {
  return { user_id: userId, display_name: name, ready: true, connected: true };
}

function transport(overrides: Partial<components["schemas"]["PartyTransportDto"]> = {}) {
  return {
    playing: true,
    position_seconds: 0,
    paused_by: null,
    session: { session_id: "party-sess", session_start_seconds: 0, tier_names: ["1080p"] },
    ...overrides,
  };
}

function partyDetail(overrides: Partial<PartyDetail> = {}): PartyDetail {
  return {
    id: "party-1",
    item_id: "item-1",
    item_title: "Test Movie",
    poster_url: "/api/v1/items/item-1/images/poster",
    state: "live",
    created_by: { user_id: "u-2", display_name: "Bob" },
    seats: [seat("u-1", "Alice"), seat("u-2", "Bob")],
    transport: transport(),
    duration_seconds: 2_590,
    recent_chat: [],
    ...overrides,
  };
}

function setupApi() {
  const api = createClientMocksFromRef(clientRef);
  api("auth.me.get").mockResolvedValue(apiOk(makeUser({ id: "u-1", display_name: "Alice" })));
  api("items.getById.get").mockResolvedValue(apiOk(mockItem()));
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
  // Party mode must NEVER mint a solo session.
  api("streaming.items.hls.get").mockResolvedValue({ data: undefined, error: undefined });
  api("streaming.hls.deleteById.delete").mockResolvedValue({ data: undefined, error: undefined });
  api("streaming.hls.path.get").mockResolvedValue({
    data: "#EXTM3U\n#EXTINF:6.0,\nsegment_000.ts",
    error: undefined,
    response: new Response(null, { status: 200 }),
  });
  api("subtitles.items.subtitles.get").mockResolvedValue(apiOk([]));
  api("items.trickplay.get").mockResolvedValue({ data: undefined, error: { code: "not_found", message: "no trickplay" } });
  api("playback.items.next_up.get").mockResolvedValue({ response: new Response(null, { status: 204 }) });
  api("playback.items.playback_sync.post").mockResolvedValue({ data: snapshot() });
  api("playback.items.playback_sync.put").mockResolvedValue({ data: undefined, error: undefined });
  api("party.parties.getById.get").mockResolvedValue(apiOk(partyDetail()));
  api("party.parties.leave.post").mockResolvedValue({ data: undefined, error: undefined });
  api("party.parties.control.post").mockResolvedValue({ response: new Response(null, { status: 204 }) });
  return api;
}


type PlayerResult = Omit<ReturnType<typeof usePlayer>, "state"> & {
  state: ReturnType<typeof usePlayer>["state"] & ReturnType<typeof usePlayerPosition>;
  position: number;
  sessionStart: number;
  duration: number;
};

function renderPartyPlayer(partyId: string) {
  const resultRef: { current: PlayerResult | null } = { current: null };
  function useLobby() {
    return { cache: useQueryClient(), ready: usePartyReady(), start: usePartyStart() };
  }
  let lobby: ReturnType<typeof useLobby>;
  function Harness() {
    lobby = useLobby();
    const player = usePlayer();
    const position = usePlayerPosition();
    resultRef.current = { ...player, ...position, state: { ...player.state, ...position } };
    const actionsRef = useRef(player.actions);
    useEffect(() => {
      actionsRef.current = player.actions;
    });
    useEffect(() => {
      actionsRef.current.open("item-1");
      if (partyId) actionsRef.current.openParty("item-1", partyId);
      return () => actionsRef.current.leave();
    }, []);
    return null;
  }
  const rootRoute = createRootRoute({
    component: () => (
      <PlayerProvider viewerId="viewer">
        <Outlet />
      </PlayerProvider>
    ),
  });
  const harnessRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/",
    component: Harness,
  });
  // Party exits must land here (the item page) — never the lobby.
  const itemRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/item/$id",
    component: () => <p>item page stub</p>,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([harnessRoute, itemRoute]),
    history: createMemoryHistory({ initialEntries: ["/"] }),
    defaultNotFoundComponent: () => null,
  });
  const utils = renderWithProvider(<RouterProvider router={router} />);
  return { resultRef, unmount: utils.unmount, router, lobby: () => lobby };
}

function videoEl(): HTMLVideoElement {
  const video = document.querySelector<HTMLVideoElement>('[data-testid="player-video"]');
  if (!video) throw new Error("no player video element rendered");
  return video;
}

function setReady(video: HTMLVideoElement, readyState: number) {
  Object.defineProperty(video, "readyState", { value: readyState, configurable: true });
  // jsdom clamps currentTime writes to the duration — give it a real one so drift seeks land.
  Object.defineProperty(video, "duration", { value: 2_590, configurable: true });
}

function emit(name: string, payload: Record<string, unknown>) {
  act(() => {
    FakeEventSource.instances[0]?.emit(name, payload);
  });
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  hlsMockRef.current = null;
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});


describe("player party mode", () => {
  beforeEach(() => {
    // Vitest 4: restoreAllMocks handles spies; resetAllMocks clears vi.fn() mocks.
    vi.restoreAllMocks();
    vi.resetAllMocks();
    vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
    // Tests that hold a manifest open override this; the default expects ready.
    vi.mocked(waitForManifestReady).mockImplementation(async () => true);
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => ({
        ok: true,
        text: async () => "#EXTM3U\n#EXTINF:6.0,\nsegment_000.ts\n",
      })),
    );
  });

  it("keeps playing through exhausted recovery and applies a missed pause on manual retry", async () => {
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
    const video = videoEl();
    setReady(video, 4);
    fireEvent.play(video);
    const pause = vi.mocked(HTMLMediaElement.prototype.pause);
    pause.mockClear();
    vi.useFakeTimers();
    const read = api("party.parties.getById.get");
    read.mockClear().mockRejectedValue(new TypeError("offline"));
    await act(async () => {
      FakeEventSource.instances[0].open();
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(read).toHaveBeenCalledTimes(5);
    expect(pause).not.toHaveBeenCalled();
    expect(screen.getByText(strings.party.syncWarning)).toBeVisible();
    read.mockResolvedValue(apiOk(partyDetail({
      transport: transport({ playing: false, position_seconds: 45 }),
    })));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: strings.party.retry }));
      await vi.advanceTimersByTimeAsync(10);
    });
    expect(read).toHaveBeenCalledTimes(6);
    expect(screen.queryByText(strings.party.syncWarning)).toBeNull();
    expect(resultRef.current?.party?.playing).toBe(false);
    expect(pause).toHaveBeenCalled();
  });

  it.each(["network", "http"])("recovers a missed pause when a %s control failure overlaps reconnect", async (failure) => {
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
    fireEvent.play(videoEl());
    await waitFor(() => expect(resultRef.current?.state.playing).toBe(true));
    const read = api("party.parties.getById.get");
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const paused = partyDetail({ transport: transport({ playing: false, position_seconds: 45 }) });
    read.mockClear().mockImplementationOnce(async () => {
      await held;
      return apiOk(paused);
    }).mockRejectedValueOnce(new TypeError("offline")).mockResolvedValue(apiOk(paused));
    const control = api("party.parties.control.post");
    if (failure === "network") control.mockRejectedValueOnce(new TypeError("offline"));
    else control.mockResolvedValueOnce({
      response: new Response(null, { status: 409 }), error: { code: "conflict", message: "stale" },
    });
    vi.useFakeTimers();
    await act(async () => { FakeEventSource.instances[0].open(); });
    expect(read).toHaveBeenCalledOnce();
    await act(async () => {
      resultRef.current?.actions.togglePlay();
      await vi.advanceTimersByTimeAsync(10);
    });
    expect(control).toHaveBeenCalledOnce();
    expect(read).toHaveBeenCalledTimes(2);
    await act(async () => { release(); await vi.advanceTimersByTimeAsync(50); });
    expect(resultRef.current?.party?.playing).toBe(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(read).toHaveBeenCalledTimes(3);
    expect(resultRef.current?.party?.playing).toBe(false);
    expect(resultRef.current?.party?.retrySync).toBeNull();
  });

  it("keeps a pause received before manifest readiness through attachment", async () => {
    setupApi();
    let ready = () => {};
    const held = new Promise<boolean>((resolve) => { ready = () => resolve(true); });
    vi.mocked(waitForManifestReady).mockReturnValue(held);
    renderPartyPlayer("party-1");
    await waitFor(() => expect(waitForManifestReady).toHaveBeenCalled());
    const play = vi.mocked(HTMLMediaElement.prototype.play);
    play.mockClear();
    vi.mocked(HTMLMediaElement.prototype.pause).mockClear();
    emit("party.transport", { transport: transport({ playing: false, position_seconds: 45 }) });
    await waitFor(() => expect(HTMLMediaElement.prototype.pause).toHaveBeenCalled());
    ready();
    await waitFor(() => expect(hlsMockRef.current?.attachMedia).toHaveBeenCalled());
    expect(play).not.toHaveBeenCalled();
  });

  it.each(["direct", "remux"])("switches the same %s mini-player item to party HLS", async (mode) => {
    const api = setupApi();
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((mime) =>
      mode === "direct" || mime.startsWith("video/mp4") ? "probably" : "");
    const { resultRef } = renderPartyPlayer("");
    await waitFor(() => expect(videoEl().src).toContain("playback_sync=true"));
    expect(videoEl().src.includes("container=mp4")).toBe(mode === "remux");
    act(() => resultRef.current?.actions.enterMini());
    act(() => {
      resultRef.current?.actions.open("item-1");
      resultRef.current?.actions.openParty("item-1", "party-1");
    });
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/party-sess/master.m3u8"));
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
  });

  it("never writes playback_state from the client in party mode", async () => {
    const api = setupApi();
    const { resultRef, unmount } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    const video = videoEl();
    setReady(video, 4);
    fireEvent.play(video);
    await waitFor(() => expect(resultRef.current?.state.playing).toBe(true));
    fireEvent.pause(video);
    fireEvent(video, new Event("ended"));
    act(() => {
      window.dispatchEvent(new Event("pagehide"));
    });
    unmount();

    expect(api("playback.items.playback_sync.put")).not.toHaveBeenCalled();
  });

  it("attaches to the party's shared session and never mints a solo session", async () => {
    const api = setupApi();
    renderPartyPlayer("party-1");

    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    expect(FakeEventSource.instances[0].url).toBe("/api/v1/parties/party-1/events");
    await waitFor(() => expect(hlsMockRef.current).not.toBeNull());
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/party-sess/master.m3u8"));
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
    expect(api("streaming.hls.deleteById.delete")).not.toHaveBeenCalled();
  });

  it("drops party mode when ?party= belongs to a DIFFERENT item — never attaches to its session", async () => {
    const api = setupApi();
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(partyDetail({ item_id: "item-OTHER", item_title: "Some Other Movie" })),
    );
    const { resultRef } = renderPartyPlayer("party-1");

    await waitFor(() => expect(resultRef.current?.party).toBeNull());
    expect(FakeEventSource.instances).toHaveLength(0);
    expect(hlsMockRef.current?.loadSource).toBeUndefined();
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
  });

  it("routes local transport actions to control POSTs without touching the element first", async () => {
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    const video = videoEl();
    // Room playing and element playing → a toggle is a PAUSE control intent.
    fireEvent.play(video);
    await waitFor(() => expect(resultRef.current?.state.playing).toBe(true));

    fireEvent.click(video);
    await vi.waitFor(() =>
      expect(api("party.parties.control.post")).toHaveBeenCalledWith("party-1", { action: "pause" }),
    );
    // The intent leaves the element alone; the broadcast transport applies the pause.
    expect(HTMLMediaElement.prototype.pause).not.toHaveBeenCalled();
    expect(resultRef.current?.state.playing).toBe(true);

    act(() => {
      resultRef.current?.actions.seek(600);
    });
    await vi.waitFor(() =>
      expect(api("party.parties.control.post")).toHaveBeenCalledWith("party-1", { action: "seek", position: 600 }),
    );
  });

  it("starts LOCAL playback when the room plays but THIS element is paused (never pauses the room)", async () => {
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    // Autoplay-blocked live join: transport says playing while the element is genuinely
    // paused, so the click means "start my playback" and must NOT send a room-wide pause.
    expect(resultRef.current?.state.playing).toBe(false);
    const playSpy = vi.mocked(HTMLMediaElement.prototype.play);
    playSpy.mockClear();

    fireEvent.click(videoEl());
    await vi.waitFor(() => expect(playSpy).toHaveBeenCalled());
    expect(api("party.parties.control.post")).not.toHaveBeenCalled();
    expect(HTMLMediaElement.prototype.pause).not.toHaveBeenCalled();
  });

  for (const action of ["ready", "start"] as const) {
    it.each(["GET", "POST"])("keeps a recovered pause across lost " + action + " events, %s first", async (first) => {
      const api = setupApi();
      const { resultRef, lobby } = renderPartyPlayer("party-1");
      await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
      await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
      const video = videoEl();
      setReady(video, 4);
      const { ready, start, cache } = lobby();
      const post = api(`party.parties.${action}.post`);
      post.mockClear();
      let releasePost = () => {};
      let releaseGet = () => {};
      const heldPost = new Promise<void>((resolve) => { releasePost = resolve; });
      const heldGet = new Promise<void>((resolve) => { releaseGet = resolve; });
      post.mockImplementationOnce(async () => {
        await heldPost;
        return apiOk(action === "ready" ? partyDetail({ state: "lobby", transport: null }) : partyDetail());
      });
      const request = action === "ready" ? ready.mutateAsync({ partyId: "party-1", ready: true })
        : start.mutateAsync("party-1");
      await waitFor(() => expect(post).toHaveBeenCalledOnce());
      vi.useFakeTimers();
      await act(async () => { FakeEventSource.instances[0].fail(); await vi.advanceTimersByTimeAsync(1000); });
      const recovered = partyDetail({
        transport: transport({ playing: false, position_seconds: 321, paused_by: { user_id: "u-2", display_name: "Bob" } }),
        seats: [seat("u-1", "Alice"), seat("u-3", "Carol")],
        recent_chat: [{ id: 5, kind: "text", body: "missed", user_id: "u-3", display_name: "Carol" }],
      });
      const get = api("party.parties.getById.get");
      get.mockClear().mockImplementationOnce(async () => { await heldGet; return apiOk(recovered); })
        .mockResolvedValue(apiOk(recovered));
      act(() => { FakeEventSource.instances[1].open(); });
      expect(get).toHaveBeenCalledOnce();
      vi.mocked(video.play).mockClear();
      for (const step of first === "GET" ? ["GET", "POST"] : ["POST", "GET"]) {
        await act(async () => {
          if (step === "POST") { releasePost(); await request; }
          else releaseGet();
          await vi.advanceTimersByTimeAsync(1);
        });
        if (step === "GET") fireEvent.timeUpdate(video);
      }
      expect(cache.getQueryData(partyKeys.detail("party-1"))).toEqual(recovered);
      expect(cache.getQueryData(partyKeys.chat("party-1"))).toEqual(recovered.recent_chat);
      expect(video.play).not.toHaveBeenCalled();
      expect(video.currentTime).toBe(321);
      expect(resultRef.current?.position).toBe(321);
      expect(resultRef.current?.party?.pausedBy?.display_name).toBe("Bob");
      expect(resultRef.current?.party?.seats.map((s) => s.user_id)).toEqual(["u-1", "u-3"]);
      expect(get).toHaveBeenCalledTimes(2);
    });
  }

  it("keeps the player paused at a newer seek when the replacement open GET resolves", async () => {
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    const video = videoEl();
    setReady(video, 4);
    vi.useFakeTimers();
    await act(async () => { FakeEventSource.instances[0].fail(); await vi.advanceTimersByTimeAsync(1000); });
    const replacement = FakeEventSource.instances[1];
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    api("party.parties.getById.get").mockImplementationOnce(async () => {
      await held;
      return apiOk(partyDetail({ seats: [seat("u-1", "Alice"), seat("u-3", "Carol")] }));
    });
    act(() => { replacement.open(); });
    const paused = { playing: false, paused_by: { user_id: "u-2", display_name: "Bob" } };
    for (const position_seconds of [42, 321]) {
      await act(async () => {
        replacement.emit("party.transport", { transport: transport({ ...paused, position_seconds }) });
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(video.currentTime).toBe(position_seconds);
      fireEvent.timeUpdate(video);
    }
    expect(resultRef.current?.position).toBe(321);
    vi.mocked(video.play).mockClear();
    await act(async () => { release(); await vi.advanceTimersByTimeAsync(0); });
    expect(resultRef.current?.party?.seats.map((s) => s.user_id)).toEqual(["u-1", "u-3"]);
    expect(video.play).not.toHaveBeenCalled();
    expect(video.currentTime).toBe(321);
    expect(resultRef.current?.position).toBe(321);
    expect(resultRef.current?.party?.pausedBy?.display_name).toBe("Bob");
  });

  it("applies server play/pause to the element and exposes the paused-by pill", async () => {
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    emit("party.transport", {
      transport: transport({
        playing: false,
        position_seconds: 42,
        paused_by: { user_id: "u-2", display_name: "Bob" },
      }),
    });
    await vi.waitFor(() => expect(HTMLMediaElement.prototype.pause).toHaveBeenCalled());
    await vi.waitFor(() => expect(resultRef.current?.party?.pausedBy?.display_name).toBe("Bob"));

    act(() => {
      resultRef.current?.actions.togglePlay();
    });
    await vi.waitFor(() =>
      expect(api("party.parties.control.post")).toHaveBeenCalledWith("party-1", { action: "play" }),
    );
  });

  it("publishes the party position at once on a live join of a paused room (scrubber not 00:00)", async () => {
    // A paused room is heartbeat-silent, and no timeupdate fires while the element sits
    // paused, so the position must be seeded from the join's own transport or the scrubber
    // stays at 00:00.
    const api = setupApi();
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(
        partyDetail({
          transport: transport({
            playing: false,
            position_seconds: 42,
            paused_by: { user_id: "u-2", display_name: "Bob" },
          }),
        }),
      ),
    );
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    expect(resultRef.current?.position).toBe(42);
    expect(resultRef.current?.sessionStart).toBe(0);
  });

  it("shows the click target on the scrubber during a party seek (no revert while the element lands)", async () => {
    // A far seek re-mints server-side, so the authoritative transport arrives only once
    // the new window's first segment exists; the scrubber must sit at the click target
    // until then instead of reverting and jumping.
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
    const video = videoEl();

    act(() => {
      resultRef.current?.actions.seek(600);
    });
    await vi.waitFor(() =>
      expect(api("party.parties.control.post")).toHaveBeenCalledWith("party-1", { action: "seek", position: 600 }),
    );
    expect(resultRef.current?.position).toBe(600);

    // The old playhead's timeupdate must not drag the thumb back while the element has not landed.
    act(() => {
      video.currentTime = 42;
      fireEvent.timeUpdate(video);
    });
    expect(resultRef.current?.position).toBe(600);

    act(() => {
      video.currentTime = 600;
      fireEvent.timeUpdate(video);
    });
    expect(resultRef.current?.position).toBe(600);
    act(() => {
      video.currentTime = 601;
      fireEvent.timeUpdate(video);
    });
    expect(resultRef.current?.position).toBe(601);
  });

  it("self-corrects only beyond the drift band while playing", async () => {
    setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
    const video = videoEl();
    setReady(video, 4);

    // Small heartbeat drift (1 s) — within tolerance, no micro-seek.
    emit("party.transport", { transport: transport({ position_seconds: 1.2 }) });
    await vi.waitFor(() => expect(video.currentTime).not.toBe(100)); // give events a beat
    expect(video.currentTime).toBe(0);

    // Big jump (server seek to 600) — beyond tolerance, snap to the anchor.
    emit("party.transport", { transport: transport({ position_seconds: 600 }) });
    await vi.waitFor(() => expect(video.currentTime).toBe(600));
    // jsdom doesn't fire timeupdate for currentTime writes — drive it manually.
    fireEvent(video, new Event("timeupdate"));
    await vi.waitFor(() => expect(resultRef.current?.state.position).toBe(600));
  });

  it("caps a near-end seek so the shared re-mint keeps an end runway", async () => {
    // Solo far-seeks cap re-anchor targets at `end − 1 s` (HLS_END_RUNWAY_S) so the tail
    // has content to encode; a party seek must send the same capped target, since a re-mint
    // anchored in the final second produces no segments and stalls the room at loading.
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    act(() => {
      resultRef.current?.actions.seek(2_590);
    });
    await vi.waitFor(() =>
      expect(api("party.parties.control.post")).toHaveBeenCalledWith("party-1", {
        action: "seek",
        position: 2_589,
      }),
    );
  });

  it("swaps the HLS source on a server re-mint (new session id)", async () => {
    setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/party-sess/master.m3u8"));
    expect(resultRef.current?.sessionStart).toBe(0);

    // Far seek by anyone → the server re-mints at 120 and broadcasts the new session;
    // the player must re-anchor on the new master URL and window start.
    emit("party.transport", {
      transport: transport({
        position_seconds: 120,
        session: { session_id: "party-sess-2", session_start_seconds: 120, tier_names: ["1080p"] },
      }),
    });
    await waitFor(() =>
      expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/party-sess-2/master.m3u8"),
    );
    await vi.waitFor(() => expect(resultRef.current?.sessionStart).toBe(120));
    // A re-mint is a server-side session swap — the client never DELETEs.
    expect(hlsMockRef.current?.destroy).not.toHaveBeenCalled();
  });

  it("routes a party burnable subtitle selection through the shared set_subtitle control", async () => {
    const api = setupApi();
    api("subtitles.items.subtitles.get").mockResolvedValue(
      apiOk([
        {
          id: "sub-pgs",
          media_item_id: "item-1",
          language: "en",
          title: null,
          format: "hdmv_pgs_subtitle",
          source: "embedded",
          forced: false,
          is_default: false,
          servable: false,
          burnable: true,
          hearing_impaired: false,
          track_index: 2,
          created_at: 0,
          updated_at: 0,
        },
      ]),
    );
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
    await waitFor(() => expect(resultRef.current?.subtitleTracks[0]?.id).toBe("sub-pgs"));

    act(() => {
      resultRef.current?.actions.setSubtitle("sub-pgs");
    });
    await vi.waitFor(() =>
      expect(api("party.parties.control.post")).toHaveBeenCalledWith("party-1", {
        action: "set_subtitle",
        track_id: "sub-pgs",
      }),
    );
    // No solo session is minted; the server re-mints the shared room session.
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
    expect(api("subtitles.items.subtitles.getById.get")).not.toHaveBeenCalled();

    // Personal Off is local only; the explicit room control clears the shared burn.
    act(() => {
      resultRef.current?.actions.setSubtitle(null);
    });
    await vi.waitFor(() => expect(resultRef.current?.state.subtitle).toBeNull());
    expect(api("party.parties.control.post")).toHaveBeenCalledTimes(1);
    act(() => {
      resultRef.current?.actions.clearPartyBurn();
    });
    await vi.waitFor(() =>
      expect(api("party.parties.control.post")).toHaveBeenLastCalledWith("party-1", {
        action: "set_subtitle",
        track_id: null,
      }),
    );
  });

  it("keeps personal text and Off local while the room is burning a bitmap track", async () => {
    const api = setupApi();
    api("subtitles.items.subtitles.get").mockResolvedValue(
      apiOk([
        {
          id: "sub-pgs",
          media_item_id: "item-1",
          language: "en",
          title: null,
          format: "hdmv_pgs_subtitle",
          source: "embedded",
          forced: false,
          is_default: false,
          servable: false,
          burnable: true,
          hearing_impaired: false,
          track_index: 2,
          created_at: 0,
          updated_at: 0,
        },
        {
          id: "sub-en",
          media_item_id: "item-1",
          language: "en",
          title: null,
          format: "vtt",
          source: "embedded",
          forced: false,
          is_default: false,
          servable: true,
          burnable: false,
          hearing_impaired: false,
          track_index: 3,
          created_at: 0,
          updated_at: 0,
        },
        {
          id: "sub-fr",
          media_item_id: "item-1",
          language: "fr",
          title: null,
          format: "vtt",
          source: "embedded",
          forced: false,
          is_default: false,
          servable: true,
          burnable: false,
          hearing_impaired: false,
          track_index: 4,
          created_at: 0,
          updated_at: 0,
        },
      ]),
    );
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
    await waitFor(() => expect(resultRef.current?.subtitleTracks.length).toBe(3));

    // The room is already burning a shared PGS track.
    emit("party.transport", {
      transport: transport({
        position_seconds: 120,
        session: {
          session_id: "party-sess-2",
          session_start_seconds: 120,
          tier_names: ["1080p"],
          subtitle_track_id: "sub-pgs",
        },
      }),
    });
    await vi.waitFor(() => expect(resultRef.current?.state.subtitle).toBe("sub-pgs"));
    const hlsCallsBefore = (api("streaming.items.hls.get").mock.calls ?? []).length;

    act(() => {
      resultRef.current?.actions.setSubtitle("sub-en");
    });
    await vi.waitFor(() => expect(resultRef.current?.state.subtitle).toBe("sub-en"));
    act(() => {
      resultRef.current?.actions.setSubtitle(null);
    });
    await vi.waitFor(() => expect(resultRef.current?.state.subtitle).toBeNull());

    expect(api("party.parties.control.post")).not.toHaveBeenCalled();
    expect((api("streaming.items.hls.get").mock.calls ?? []).length).toBe(hlsCallsBefore);
    expect(resultRef.current?.party?.burnedSubtitleTrackId).toBe("sub-pgs");

    // Only the explicit party clear control clears the shared room burn.
    act(() => {
      resultRef.current?.actions.clearPartyBurn();
    });
    await vi.waitFor(() =>
      expect(api("party.parties.control.post")).toHaveBeenCalledWith("party-1", {
        action: "set_subtitle",
        track_id: null,
      }),
    );
  });

  it("mirrors the room-selected burn track into local subtitle state and clears it when the room clears", async () => {
    const api = setupApi();
    api("subtitles.items.subtitles.get").mockResolvedValue(
      apiOk([
        {
          id: "sub-pgs",
          media_item_id: "item-1",
          language: "en",
          title: null,
          format: "hdmv_pgs_subtitle",
          source: "embedded",
          forced: false,
          is_default: false,
          servable: false,
          burnable: true,
          hearing_impaired: false,
          track_index: 2,
          created_at: 0,
          updated_at: 0,
        },
      ]),
    );
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());
    await waitFor(() => expect(resultRef.current?.subtitleTracks[0]?.id).toBe("sub-pgs"));

    emit("party.transport", {
      transport: transport({
        position_seconds: 120,
        session: {
          session_id: "party-sess-2",
          session_start_seconds: 120,
          tier_names: ["1080p"],
          subtitle_track_id: "sub-pgs",
        },
      }),
    });
    await vi.waitFor(() => expect(resultRef.current?.state.subtitle).toBe("sub-pgs"));
    // A burned bitmap track is already in the video — no WebVTT fetch.
    expect(api("subtitles.items.subtitles.getById.get")).not.toHaveBeenCalled();
    await waitFor(() =>
      expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/party-sess-2/master.m3u8"),
    );

    // Another member clears the room burn track; the local bitmap selection clears.
    emit("party.transport", {
      transport: transport({
        position_seconds: 120,
        session: {
          session_id: "party-sess-3",
          session_start_seconds: 120,
          tier_names: ["1080p"],
          subtitle_track_id: null,
        },
      }),
    });
    await vi.waitFor(() => expect(resultRef.current?.state.subtitle).toBeNull());
  });

  it("exits party mode cleanly on item completion (no failure overlay)", async () => {
    setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    emit("party.ended", { reason: "item_completed" });
    await vi.waitFor(() => expect(resultRef.current?.party?.failureMessage).toBeNull());
    expect(resultRef.current?.state.videoError).toBeNull();
  });

  it("shows the party-specific failure on stream_failed instead of a solo retry", async () => {
    setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    emit("party.ended", { reason: "stream_failed" });
    await vi.waitFor(() => expect(resultRef.current?.state.videoError).toBe(strings.party.streamFailed));
    expect(resultRef.current?.party?.failureMessage).toBe(strings.party.streamFailed);
  });

  it("leaves via the leave POST and never DELETEs the shared session on unmount", async () => {
    const api = setupApi();
    const { resultRef, unmount } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    await act(async () => {
      await resultRef.current?.actions.leaveParty();
    });
    expect(api("party.parties.leave.post")).toHaveBeenCalledWith("party-1");

    // Unmounting the player page must not DELETE the party session — the SSE close is the departure signal.
    unmount();
    expect(api("streaming.hls.deleteById.delete")).not.toHaveBeenCalled();
  });

  it("counts only CONNECTED seats as watching — a member not in the player is not presence", async () => {
    // Presence means watching: Bob's seat is not armed by a room SSE (Away in its
    // grace), so the presence stack must not show a phantom "2 watching".
    const api = setupApi();
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(
        partyDetail({
          seats: [
            { user_id: "u-1", display_name: "Alice", ready: true, connected: true },
            { user_id: "u-2", display_name: "Bob", ready: true, connected: false },
          ],
        }),
      ),
    );
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(resultRef.current?.party?.active).toBe(true));

    await vi.waitFor(() => {
      expect(resultRef.current?.party?.seats).toEqual([
        { user_id: "u-1", display_name: "Alice", ready: true, connected: true },
      ]);
    });
  });

  it("shows the pause card while THIS member is still loading a re-minted window (no spinner over a paused room)", async () => {
    // A paused room is ROOM state, so its card must stay in the foreground even for a
    // member still loading a re-minted window; gating it on local readiness would hide it behind the spinner.
    setupApi();
    renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/party-sess/master.m3u8"));

    // Hold the NEW session's manifest open, keyed by id: mount effects may poll once
    // more, so a bare mockReturnValueOnce could be consumed early.
    const firstInstance = hlsMockRef.current;
    vi.mocked(waitForManifestReady).mockImplementation(async (sessionId: string) =>
      sessionId === "party-sess-2" ? new Promise<boolean>(() => {}) : true,
    );
    emit("party.transport", {
      transport: transport({
        playing: false,
        position_seconds: 120,
        paused_by: { user_id: "u-2", display_name: "Bob" },
        session: { session_id: "party-sess-2", session_start_seconds: 120, tier_names: ["1080p"] },
      }),
    });
    // The swap tore the old window down…
    await vi.waitFor(() => expect(firstInstance?.destroy).toHaveBeenCalled());
    // …and no replacement exists yet — the new window is held in its manifest wait,
    // so the element reports waiting (buffering).
    expect(hlsMockRef.current).toBe(firstInstance);
    fireEvent(videoEl(), new Event("waiting"));

    // The room is paused: the card is the foreground even mid-load.
    expect(screen.getByText(strings.party.pausedBy("Bob"))).toBeInTheDocument();
    // …never the "starting stream" spinner (the regression this pins).
    expect(screen.queryByText(strings.player.startingStream)).not.toBeInTheDocument();
  });

  it("never offers up-next in party mode — the fetch is disabled and the card never shows at media end", async () => {
    // A party is single-item with no queue, so a member whose media ends must NOT be
    // offered a solo advance to the next episode; the next-up query stays disabled.
    const api = setupApi();
    api("items.getById.get").mockResolvedValue(apiOk(mockItem({ season_id: "season", episode_number: 1 })));
    api("shows.seasons.getById.get").mockResolvedValue(apiOk({
      season: { id: "season", season_number: 1 },
      show: { id: "show", title: "Series" },
    }));
    api("playback.items.next_up.get").mockResolvedValue(apiOk(mockItem({ id: "item-2", title: "Next Episode" })));
    renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    fireEvent(videoEl(), new Event("ended"));

    expect(screen.queryByText(strings.player.upNext)).not.toBeInTheDocument();
    expect(api("playback.items.next_up.get")).not.toHaveBeenCalled();
    expect(api("playback.items.previous_episode.get")).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: strings.player.episodes })).not.toBeInTheDocument();
  });

  it("the top-bar close (X) opens the confirm, POSTs the leave, and lands on the item page", async () => {
    // X routes through the dialog; the exit target is the item page — never the lobby,
    // which the last leaver tears down (404).
    const api = setupApi();
    renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    fireEvent.click(screen.getByRole("button", { name: strings.party.leaveParty }));
    await screen.findByText(strings.party.leaveConfirmTitle);
    expect(api("party.parties.leave.post")).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: strings.party.leave }));
    await vi.waitFor(() => expect(api("party.parties.leave.post")).toHaveBeenCalledWith("party-1"));
    await vi.waitFor(() => expect(screen.queryByText(strings.party.leaveConfirmTitle)).not.toBeInTheDocument());
    expect(await screen.findByText("item page stub")).toBeInTheDocument();
  });

  it("leaves only through the confirm dialog — the departure POST waits for its Leave button", async () => {
    // Leaving a party is deliberately confirmed: the request opens the dialog, and the
    // POST (plus the continuation) fires only on its Leave button.
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    let left = false;
    act(() => {
      resultRef.current?.actions.requestPartyLeave(() => {
        left = true;
      });
    });
    expect(await screen.findByText(strings.party.leaveConfirmTitle)).toBeInTheDocument();
    expect(api("party.parties.leave.post")).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: strings.party.leave }));
    await vi.waitFor(() => expect(api("party.parties.leave.post")).toHaveBeenCalledWith("party-1"));
    await vi.waitFor(() => expect(left).toBe(true));
    await vi.waitFor(() => expect(screen.queryByText(strings.party.leaveConfirmTitle)).not.toBeInTheDocument());
  });

  it("cancelling the leave dialog keeps the party — no POST, no continuation", async () => {
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    let left = false;
    act(() => {
      resultRef.current?.actions.requestPartyLeave(() => {
        left = true;
      });
    });
    await screen.findByText(strings.party.leaveConfirmTitle);

    fireEvent.click(screen.getByRole("button", { name: strings.common.cancel }));
    await vi.waitFor(() => expect(screen.queryByText(strings.party.leaveConfirmTitle)).not.toBeInTheDocument());
    expect(api("party.parties.leave.post")).not.toHaveBeenCalled();
    expect(left).toBe(false);
  });

  it("confirms before the mini-player's close leaves a party — cancel keeps the room playing", async () => {
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    act(() => {
      resultRef.current?.actions.enterMini();
    });
    expect(resultRef.current?.state.isMini).toBe(true);

    // The mini close stops watching — in a party that is a leave, so it is gated on the same confirm.
    fireEvent.click(screen.getByRole("button", { name: strings.player.miniClose }));
    await screen.findByText(strings.party.leaveConfirmTitle);
    expect(api("party.parties.leave.post")).not.toHaveBeenCalled();
    expect(resultRef.current?.state.isMini).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: strings.common.cancel }));
    await vi.waitFor(() => expect(screen.queryByText(strings.party.leaveConfirmTitle)).not.toBeInTheDocument());
    expect(api("party.parties.leave.post")).not.toHaveBeenCalled();
    expect(resultRef.current?.state.isMini).toBe(true);
    expect(document.querySelector('[data-testid="player-stage"]')).not.toBeNull();
  });
});
