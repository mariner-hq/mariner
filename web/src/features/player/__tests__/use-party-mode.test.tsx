import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useEffect, useRef } from "react";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import type { components } from "@/types/api";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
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
  api("playback.items.next_up.get").mockResolvedValue({ data: undefined, error: undefined });
  api("playback.items.playback_state.get").mockResolvedValue({ data: undefined, error: { code: "not_found", message: "no row" } });
  api("playback.items.playback_state.put").mockResolvedValue({ data: undefined, error: undefined });
  api("party.parties.getById.get").mockResolvedValue(apiOk(partyDetail()));
  api("party.parties.leave.post").mockResolvedValue({ data: undefined, error: undefined });
  api("party.parties.control.post").mockResolvedValue({ data: undefined, error: undefined });
  return api;
}

/* ------------------------------------------------------------------ */
/*  Harness: PlayerPage equivalent — opens the item in party mode.      */
/* ------------------------------------------------------------------ */

type PlayerResult = Omit<ReturnType<typeof usePlayer>, "state"> & {
  state: ReturnType<typeof usePlayer>["state"] & ReturnType<typeof usePlayerPosition>;
  position: number;
  sessionStart: number;
  duration: number;
};

function renderPartyPlayer(partyId: string) {
  const resultRef: { current: PlayerResult | null } = { current: null };
  function Harness() {
    const player = usePlayer();
    const position = usePlayerPosition();
    resultRef.current = { ...player, ...position, state: { ...player.state, ...position } };
    const actionsRef = useRef(player.actions);
    useEffect(() => {
      actionsRef.current = player.actions;
    });
    useEffect(() => {
      actionsRef.current.open("item-1");
      actionsRef.current.openParty("item-1", partyId);
      return () => actionsRef.current.leave();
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
  return { resultRef, unmount: utils.unmount, router };
}

function videoEl(): HTMLVideoElement {
  const video = document.querySelector<HTMLVideoElement>('[data-testid="player-video"]');
  if (!video) throw new Error("no player video element rendered");
  return video;
}

function setReady(video: HTMLVideoElement, readyState: number) {
  Object.defineProperty(video, "readyState", { value: readyState, configurable: true });
  // jsdom clamps currentTime writes to the duration — give the element a real
  // one so drift seeks land (same trick as the solo media-state helper).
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
  vi.unstubAllGlobals();
});

/* ------------------------------------------------------------------ */
/*  Tests                                                              */
/* ------------------------------------------------------------------ */

describe("player party mode", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
    // A test that holds a specific session's manifest open replaces the
    // default; every other test expects the ready manifest.
    vi.mocked(waitForManifestReady).mockImplementation(async () => true);
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => ({
        ok: true,
        text: async () => "#EXTM3U\n#EXTINF:6.0,\nsegment_000.ts\n",
      })),
    );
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
    // The party detail proves the room is for another item (stale share,
    // forged URL) — the guard must not play that item's stream here.
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(partyDetail({ item_id: "item-OTHER", item_title: "Some Other Movie" })),
    );
    const { resultRef } = renderPartyPlayer("party-1");

    await waitFor(() => expect(resultRef.current?.party).toBeNull());
    // No SSE for the mismatched room and no attach to its shared session.
    expect(FakeEventSource.instances).toHaveLength(0);
    expect(hlsMockRef.current?.loadSource).toBeUndefined();
    expect(api("streaming.items.hls.get")).not.toHaveBeenCalled();
  });

  it("routes local transport actions to control POSTs without touching the element first", async () => {
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    const video = videoEl();
    // The room is playing AND this member's element is genuinely playing — a
    // toggle means PAUSE (a control intent).
    fireEvent.play(video);
    await waitFor(() => expect(resultRef.current?.state.playing).toBe(true));

    fireEvent.click(video);
    await vi.waitFor(() =>
      expect(api("party.parties.control.post")).toHaveBeenCalledWith("party-1", { action: "pause" }),
    );
    // The intent left the element alone (the transport broadcast applies the
    // pause) — the click only routed the control POST.
    expect(HTMLMediaElement.prototype.pause).not.toHaveBeenCalled();
    expect(resultRef.current?.state.playing).toBe(true); // element untouched

    // Seek intents route out too (skip pills / scrub use the same layer).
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

    // Autoplay-blocked live join: the transport says playing while the
    // element is genuinely paused — the click means "start my playback", and
    // must NOT send a room-wide pause (MAR-049 round: control inversion).
    expect(resultRef.current?.state.playing).toBe(false);
    const playSpy = vi.mocked(HTMLMediaElement.prototype.play);
    playSpy.mockClear();

    fireEvent.click(videoEl());
    await vi.waitFor(() => expect(playSpy).toHaveBeenCalled());
    expect(api("party.parties.control.post")).not.toHaveBeenCalled();
    expect(HTMLMediaElement.prototype.pause).not.toHaveBeenCalled();
  });

  it("applies server play/pause to the element and exposes the paused-by pill", async () => {
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    // The server pauses (paused_by Bob) — the element must pause.
    emit("party.transport", {
      transport: transport({
        playing: false,
        position_seconds: 42,
        paused_by: { user_id: "u-2", display_name: "Bob" },
      }),
    });
    await vi.waitFor(() => expect(HTMLMediaElement.prototype.pause).toHaveBeenCalled());
    await vi.waitFor(() => expect(resultRef.current?.party?.pausedBy?.display_name).toBe("Bob"));

    // Resume via the intercepted togglePlay → play intent.
    act(() => {
      resultRef.current?.actions.togglePlay();
    });
    await vi.waitFor(() =>
      expect(api("party.parties.control.post")).toHaveBeenCalledWith("party-1", { action: "play" }),
    );
  });

  it("publishes the party position at once on a live join of a paused room (scrubber not 00:00)", async () => {
    // A paused room is heartbeat-silent — a joiner never gets a later
    // transport, and no timeupdate fires while the element sits paused. The
    // position state must be seeded from the join's own transport, or the
    // scrubber would stay at its initial 00:00 even though the frame is at
    // the party position (MAR-049).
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
    expect(resultRef.current?.sessionStart).toBe(0); // the window started at 0
  });

  it("shows the click target on the scrubber during a party seek (no revert while the element lands)", async () => {
    // MAR-049: a far seek re-mints server-side, so the authoritative transport
    // arrives only once the new window's first segment exists. The scrubber
    // must sit at the click target during that window (solo re-anchors
    // instantly) instead of reverting to the old playhead, then jumping.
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
    // The scrubber is already at the click target (optimistic).
    expect(resultRef.current?.position).toBe(600);

    // The old playhead's timeupdate must not drag the thumb back while the
    // element has not landed at the target.
    act(() => {
      video.currentTime = 42;
      fireEvent.timeUpdate(video);
    });
    expect(resultRef.current?.position).toBe(600);

    // Once the element reaches the target, live tracking resumes.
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
    // The reducer position follows via the element's timeupdate event (jsdom
    // doesn't fire it for currentTime writes — drive it like the solo tests).
    fireEvent(video, new Event("timeupdate"));
    await vi.waitFor(() => expect(resultRef.current?.state.position).toBe(600));
  });

  it("caps a near-end seek so the shared re-mint keeps an end runway", async () => {
    // MAR-049: solo far-seeks cap re-anchor targets at `end − 1 s`
    // (HLS_END_RUNWAY_S) so the tail transcode has content to encode; the
    // party seek must send the same capped target — a re-mint anchored in the
    // final second produces no segments and stalls the whole room at loading.
    const api = setupApi();
    const { resultRef } = renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    // The fixture's probed duration is 2590 s — seeking to the very end sends
    // 2589 (end − 1), never 2590.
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

    // Far seek by anyone → the server re-mints at 120 and broadcasts the new
    // session. The player must re-anchor: new master URL + window start 120.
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

    // Unmounting the player page (leave/close path) must not DELETE the party
    // session — the room's departure signal is the SSE close, server-side.
    unmount();
    expect(api("streaming.hls.deleteById.delete")).not.toHaveBeenCalled();
  });

  it("counts only CONNECTED seats as watching — a member not in the player is not presence", async () => {
    // MAR-049: presence means watching. Bob left the player (his seat is no
    // longer armed by a room SSE — it is Away within its grace), so the
    // caller's presence stack must show Alice alone, never a phantom "2
    // watching" (the stale-count complaint).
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
    // MAR-049 round-8: a paused room is ROOM state. One member mid re-anchor
    // (buffering the new window's first frame) used to stare at the loading
    // spinner while the other saw "X paused — Resume together" — the pause
    // card was gated behind the local player's ready state. A paused room
    // cannot make progress until someone resumes, so the card must be the
    // foreground for the still-loading member too.
    setupApi();
    renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalledWith("/api/v1/hls/party-sess/master.m3u8"));

    // A far seek re-mints (new session id). Hold the NEW session's manifest
    // open (keyed by id — mount effects may poll once more, so a bare
    // mockReturnValueOnce could be consumed early) so this member stays in
    // the attaching/preparing state.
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
    // The swap tore the old window down (its hls.js instance is destroyed)…
    await vi.waitFor(() => expect(firstInstance?.destroy).toHaveBeenCalled());
    // …and no replacement instance exists yet — the new window is still held
    // in its manifest wait, so the element reports waiting (buffering).
    expect(hlsMockRef.current).toBe(firstInstance);
    fireEvent(videoEl(), new Event("waiting"));

    // The room is paused: the card is the foreground even mid-load…
    expect(screen.getByText(strings.party.pausedBy("Bob"))).toBeInTheDocument();
    // …never the "starting stream" spinner that used to bury it.
    expect(screen.queryByText(strings.player.startingStream)).not.toBeInTheDocument();
  });

  it("never offers up-next in party mode — the fetch is disabled and the card never shows at media end", async () => {
    // MAR-049: a party is single-item with no queue. A member whose media
    // ends must NOT be offered a solo advance to the next episode (which
    // would drop the shared room behind their back); the next-up query is
    // disabled and the media end stays in the normal ended state.
    const api = setupApi();
    api("playback.items.next_up.get").mockResolvedValue(apiOk(mockItem({ id: "item-2", title: "Next Episode" })));
    renderPartyPlayer("party-1");
    await waitFor(() => expect(hlsMockRef.current?.loadSource).toHaveBeenCalled());

    fireEvent(videoEl(), new Event("ended"));

    expect(screen.queryByText(strings.player.upNext)).not.toBeInTheDocument();
    expect(api("playback.items.next_up.get")).not.toHaveBeenCalled();
  });

  it("the top-bar close (X) opens the confirm, POSTs the leave, and lands on the item page", async () => {
    // X routes through the dialog, and the exit target is the item page —
    // never the lobby, which the last leaver tears down (404).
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
    // MAR-049: leaving a party is a deliberately confirmed action. Requesting
    // a leave (chrome Back/Close, mini close) opens the dialog; the POST
    // fires only on its Leave button, and the continuation runs afterwards.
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

    // The mini close stops watching — in a party that is a leave, so the
    // close is gated on the same confirm before the room is dropped.
    fireEvent.click(screen.getByRole("button", { name: strings.player.miniClose }));
    await screen.findByText(strings.party.leaveConfirmTitle);
    expect(api("party.parties.leave.post")).not.toHaveBeenCalled();
    expect(resultRef.current?.state.isMini).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: strings.common.cancel }));
    await vi.waitFor(() => expect(screen.queryByText(strings.party.leaveConfirmTitle)).not.toBeInTheDocument());
    expect(api("party.parties.leave.post")).not.toHaveBeenCalled();
    // Still in the mini player — nothing was closed.
    expect(resultRef.current?.state.isMini).toBe(true);
    expect(document.querySelector('[data-testid="player-stage"]')).not.toBeNull();
  });
});
