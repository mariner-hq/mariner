import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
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

// Force the direct-play branch so the test never loads hls.js.
vi.mock("@/features/player/lib/direct-play", () => ({
  explainPlaybackMode: () => ({ mode: "direct", reason: "direct_supported" }),
}));

import { GuestPlayer } from "@/features/guest/GuestPlayer";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);
const itemGetMock = mocks("share.items.getById.get");
const scopeGetMock = mocks("share.getById.get");
const techGetMock = mocks("share.items.technical_info.get");
const subtitlesGetMock = mocks("share.items.subtitles.get");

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
  itemGetMock.mockReset();
  scopeGetMock.mockReset();
  techGetMock.mockReset();
  subtitlesGetMock.mockReset();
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
});
