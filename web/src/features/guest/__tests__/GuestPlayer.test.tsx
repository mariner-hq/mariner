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

// Force the direct-play branch so the test never loads hls.js.
vi.mock("@/features/player/lib/direct-play", () => ({
  explainPlaybackMode: () => ({ mode: "direct", reason: "direct_supported" }),
}));

import { GuestPlayer } from "@/features/guest/GuestPlayer";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);
const itemGetMock = mocks("share.items.getById.get");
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
  techGetMock.mockReset();
  subtitlesGetMock.mockReset();
  techGetMock.mockResolvedValue(apiOk({ summary: null, audio_tracks: [], subtitle_tracks: [] }));
  subtitlesGetMock.mockResolvedValue(apiOk([]));
});

describe("GuestPlayer", () => {
  it("shows a tap-to-play overlay and a subtitle selector", async () => {
    itemGetMock.mockResolvedValue(apiOk({ id: "i-1", title: "A Movie" }));
    subtitlesGetMock.mockResolvedValue(
      apiOk([
        {
          id: "sub-1",
          media_item_id: "i-1",
          language: "eng",
          title: "English",
          format: "srt",
          source: "external",
          servable: true,
          forced: false,
          is_default: false,
          hearing_impaired: false,
          created_at: 0,
        },
      ]),
    );

    const { container } = renderPlayer();
    expect(await screen.findByText("A Movie")).toBeInTheDocument();

    const video = container.querySelector("video");
    expect(video).not.toBeNull();
    // Wait for the source to be attached (mode decided), then signal readiness.
    await waitFor(() => expect(video!.getAttribute("src")).toBeTruthy());
    fireEvent(video!, new Event("canplay"));

    expect(await screen.findByText(strings.guest.tapToPlay)).toBeInTheDocument();
    expect(screen.getByLabelText(strings.guest.subtitles)).toBeInTheDocument();
  });

  it("shows an expiry state when the item is out of scope", async () => {
    itemGetMock.mockResolvedValue({
      error: { code: "share_token_expired", message: "expired" },
    });

    renderPlayer();

    expect(await screen.findByText(strings.guest.expired)).toBeInTheDocument();
  });

  it("shows the revoked copy for a revoked token", async () => {
    itemGetMock.mockResolvedValue({
      error: { code: "share_token_revoked", message: "revoked" },
    });

    renderPlayer();

    expect(await screen.findByText(strings.guest.revoked)).toBeInTheDocument();
  });
});
