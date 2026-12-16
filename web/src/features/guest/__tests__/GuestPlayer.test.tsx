import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const { playbackMode } = vi.hoisted(
  (): { playbackMode: { mode: "direct" | "hls" | "remux" } } => ({
    playbackMode: { mode: "direct" },
  }),
);

vi.mock("@/features/player/lib/direct-play", () => ({
  explainPlaybackMode: () => ({ mode: playbackMode.mode, reason: "direct_supported" }),
}));

vi.mock("hls.js", () => {
  class MockHls {
    static isSupported = () => true;
    static Events = { LEVELS_UPDATED: "levels", ERROR: "error" };
    static ErrorTypes = { NETWORK_ERROR: "network", MEDIA_ERROR: "media" };
    currentLevel = -1;
    loadSource = vi.fn();
    attachMedia = vi.fn();
    destroy = vi.fn();
    startLoad = vi.fn();
    recoverMediaError = vi.fn();
    on = vi.fn();
    off = vi.fn();
  }
  return { default: MockHls };
});

import { GuestPlayer } from "@/features/guest/GuestPlayer";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);
const itemGetMock = mocks("share.items.getById.get");
const scopeGetMock = mocks("share.getById.get");
const techGetMock = mocks("share.items.technical_info.get");
const subtitlesGetMock = mocks("share.items.subtitles.get");
const hlsGetMock = mocks("share.items.hls.get");
const hlsDeleteMock = mocks("share.hls.deleteById.delete");

function renderPlayer() {
  const rootRoute = createRootRoute({ component: Outlet });
  const watchRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/share/$token/watch/$id",
    component: GuestPlayer,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([watchRoute]),
    history: createMemoryHistory({ initialEntries: ["/share/tok/watch/i-1"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  playbackMode.mode = "direct";
  itemGetMock.mockReset();
  scopeGetMock.mockReset();
  techGetMock.mockReset();
  subtitlesGetMock.mockReset();
  hlsGetMock.mockReset();
  hlsDeleteMock.mockReset();
  hlsDeleteMock.mockResolvedValue({ data: undefined, error: undefined });
  hlsGetMock.mockResolvedValue(
    apiOk({
      session_id: "gsess-1",
      master_playlist_url: "/api/v1/share/tok/hls/gsess-1/master.m3u8",
      active_tiers: ["source"],
      duration_seconds: 100,
      start_seconds: 0,
    }),
  );
  techGetMock.mockResolvedValue(apiOk({ probe_state: "pending", probe_attempts: 0, summary: null, audio_tracks: [], subtitle_tracks: [] }));
  subtitlesGetMock.mockResolvedValue(apiOk([]));
  scopeGetMock.mockResolvedValue(
    apiOk({ scope_type: "item", item: null, library: null, libraries: null, expires_at: null }),
  );
});

describe("GuestPlayer", () => {
  it("renders the shared player chrome with a play control", async () => {
    itemGetMock.mockResolvedValue(apiOk({ id: "i-1", title: "A Movie" }));

    const { container } = renderPlayer();
    expect(await screen.findByText("A Movie")).toBeInTheDocument();

    const video = container.querySelector("video");
    expect(video).not.toBeNull();
    fireEvent(video!, new Event("canplay"));

    expect((await screen.findAllByRole("button", { name: strings.player.play })).length).toBeGreaterThan(0);
  });

  it("shows the revoked copy when the token is revoked mid-playback", async () => {
    itemGetMock.mockResolvedValue(apiOk({ id: "i-1", title: "A Movie" }));
    scopeGetMock.mockResolvedValue({
      error: { code: "share_token_revoked", message: "revoked" },
    });

    const { container } = renderPlayer();
    await screen.findByText("A Movie");

    const video = container.querySelector("video");
    expect(video).not.toBeNull();
    // Simulate a media failure after the link was revoked (the segment 401
    // path); the player must re-validate and show the honest copy.
    fireEvent(video!, new Event("error"));

    expect(await screen.findByText(strings.guest.revoked)).toBeInTheDocument();
  });

  it("shows an expiry state when the item is out of scope", async () => {
    itemGetMock.mockResolvedValue({
      error: { code: "share_token_expired", message: "expired" },
    });

    renderPlayer();

    expect(await screen.findByText(strings.guest.expired)).toBeInTheDocument();
  });

  it("shows the invalid copy for an unknown token", async () => {
    itemGetMock.mockResolvedValue({
      error: { code: "share_token_invalid", message: "invalid" },
    });

    renderPlayer();

    expect(await screen.findByText(strings.guest.invalidLink)).toBeInTheDocument();
  });

  it("disables burnable bitmap tracks in direct play", async () => {
    itemGetMock.mockResolvedValue(apiOk({ id: "i-1", title: "A Movie" }));
    subtitlesGetMock.mockResolvedValue(
      apiOk([
        {
          id: "sub-pgs",
          media_item_id: "i-1",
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
    renderPlayer();
    expect(await screen.findByText("A Movie")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.player.settings }));
    fireEvent.click(await screen.findByRole("tab", { name: strings.player.subtitles }));
    expect(screen.getByRole("button", { name: /English/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: strings.player.subtitleImageGroup })).toBeInTheDocument();
    expect(screen.queryByText(strings.player.subtitleBurnInUnavailable)).not.toBeInTheDocument();
  });

  it("enables burnable bitmap tracks during HLS and re-mints the guest session with burn-in", async () => {
    playbackMode.mode = "hls";
    itemGetMock.mockResolvedValue(apiOk({ id: "i-1", title: "A Movie" }));
    subtitlesGetMock.mockResolvedValue(
      apiOk([
        {
          id: "sub-pgs",
          media_item_id: "i-1",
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
    hlsGetMock
      .mockResolvedValueOnce(
        apiOk({
          session_id: "gsess-1",
          master_playlist_url: "/api/v1/share/tok/hls/gsess-1/master.m3u8",
          active_tiers: ["source"],
          duration_seconds: 100,
          start_seconds: 0,
        }),
      )
      .mockResolvedValueOnce(
        apiOk({
          session_id: "gsess-2",
          master_playlist_url: "/api/v1/share/tok/hls/gsess-2/master.m3u8",
          active_tiers: ["source"],
          duration_seconds: 100,
          start_seconds: 42,
        }),
      );

    const { container } = renderPlayer();
    expect(await screen.findByText("A Movie")).toBeInTheDocument();
    await waitFor(() => expect(hlsGetMock).toHaveBeenCalled());
    const video = container.querySelector("video");
    expect(video).not.toBeNull();
    Object.defineProperty(video!, "duration", { value: 100, configurable: true });
    video!.currentTime = 42;

    fireEvent.click(screen.getByRole("button", { name: strings.player.settings }));
    fireEvent.click(await screen.findByRole("tab", { name: strings.player.subtitles }));
    const row = screen.getByRole("button", { name: /English/ });
    expect(row).toBeEnabled();
    expect(screen.queryByText(strings.player.subtitleBurnIn)).not.toBeInTheDocument();
    fireEvent.click(row);

    await waitFor(() =>
      expect(hlsGetMock).toHaveBeenLastCalledWith(
        "tok",
        "i-1",
        expect.objectContaining({ start_seconds: 42, subtitle_track_id: "sub-pgs" }),
      ),
    );
    await waitFor(() =>
      expect(hlsDeleteMock).toHaveBeenCalledWith(
        "tok",
        "gsess-1",
        expect.objectContaining({ client_session_id: expect.any(String) }),
        expect.objectContaining({ keepalive: true }),
      ),
    );
  });
});
