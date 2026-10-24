import { beforeEach, describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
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

import { GuestSharePage } from "@/pages/guest/GuestSharePage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);
const scopeGetMock = mocks("share.getById.get");
const itemsGetMock = mocks("share.items.get");

function renderGuestShare(token: string) {
  const rootRoute = createRootRoute({ component: Outlet });
  const shareRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/share/$token",
    component: GuestSharePage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([shareRoute]),
    history: createMemoryHistory({ initialEntries: [`/share/${token}`] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  scopeGetMock.mockReset();
  itemsGetMock.mockReset();
});

describe("GuestSharePage", () => {
  it("shows the invitation landing for a valid library token", async () => {
    scopeGetMock.mockResolvedValue(
      apiOk({
        scope_type: "library",
        library: { id: "lib-1", name: "Movies", library_type: "movie", item_count: 0 },
        item: null,
        libraries: null,
        expires_at: null,
      }),
    );

    renderGuestShare("tok-1");

    expect(await screen.findByText(strings.guest.landingTitle)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.guest.browse })).toBeInTheDocument();
  });

  it("shows the expired state for an expired token", async () => {
    scopeGetMock.mockResolvedValue({
      error: { code: "share_token_expired", message: "expired" },
    });

    renderGuestShare("tok-expired");

    expect(await screen.findByText(strings.guest.expired)).toBeInTheDocument();
  });

  it("shows the revoked state for a revoked token", async () => {
    scopeGetMock.mockResolvedValue({
      error: { code: "share_token_revoked", message: "revoked" },
    });

    renderGuestShare("tok-revoked");

    expect(await screen.findByText(strings.guest.revoked)).toBeInTheDocument();
  });

  it("lists the shared libraries for a server token", async () => {
    scopeGetMock.mockResolvedValue(
      apiOk({
        scope_type: "server",
        library: null,
        item: null,
        libraries: [
          { id: "lib-1", name: "Movies", library_type: "movie", item_count: 0 },
          { id: "lib-2", name: "Shows", library_type: "tv", item_count: 0 },
        ],
        expires_at: null,
      }),
    );

    renderGuestShare("tok-server");

    // The landing gates the content.
    const browse = await screen.findByRole("button", { name: strings.guest.browse });
    browse.click();

    expect(await screen.findByText("Movies")).toBeInTheDocument();
    expect(screen.getByText("Shows")).toBeInTheDocument();
  });
});
