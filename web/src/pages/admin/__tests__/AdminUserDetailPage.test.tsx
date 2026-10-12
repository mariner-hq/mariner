import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeLibrary } from "@/test/factories";
import { apiOk } from "@/test/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AdminUserDetailPage } from "@/pages/admin/AdminUserDetailPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);

const getByIdMock = mocks("users.getById.get");
const updateMock = mocks("users.update.put");
const librariesGetMock = mocks("users.libraries.get");
const librariesPutMock = mocks("users.libraries.put");
const statsGetMock = mocks("users.stats.get");
const librariesListMock = mocks("libraries.list.get");

const ALICE = {
  id: "u-1",
  username: "alice",
  display_name: "Alice",
  is_admin: true,
  profile: {
    id: "p-1",
    display_name: "Alice",
    kind: "standard",
    avatar_key: null,
    max_content_rating: "PG-13",
    created_at: 0,
    updated_at: 0,
  },
  created_at: 0,
  updated_at: 0,
};

// Mirrors the app's route nesting (router.ts) so the page's
// `useParams({ from: "/auth-guard/shell/admin/users/$id" })` resolves.
function renderAdminUserDetail() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const userDetailRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/users/$id",
    component: AdminUserDetailPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([userDetailRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/users/u-1"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  getByIdMock.mockReset();
  updateMock.mockReset();
  librariesGetMock.mockReset();
  librariesPutMock.mockReset();
  statsGetMock.mockReset();
  librariesListMock.mockReset();
});

describe("AdminUserDetailPage", () => {
  it("renders the user profile with the parental-controls tab", async () => {
    getByIdMock.mockResolvedValue(apiOk(ALICE));

    renderAdminUserDetail();

    expect(await screen.findByRole("heading", { name: "Alice" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: strings.admin.users.parental })).toBeInTheDocument();
    // The server rating seeds the select; the PIN is never exposed.
    expect(screen.getByLabelText<HTMLSelectElement>(strings.admin.users.maxRating).value).toBe("PG-13");
  });

  it("saves the parental settings through the update endpoint", async () => {
    getByIdMock.mockResolvedValue(apiOk(ALICE));
    updateMock.mockResolvedValue(apiOk(ALICE));

    renderAdminUserDetail();
    await screen.findByRole("heading", { name: "Alice" });

    fireEvent.change(screen.getByLabelText(strings.admin.users.pin), { target: { value: "1234" } });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.users.save }));

    await waitFor(() =>
      expect(updateMock).toHaveBeenCalledWith("u-1", {
        display_name: "Alice",
        is_admin: true,
        max_content_rating: "PG-13",
        pin: "1234",
        kind: "standard",
      }),
    );
    expect(await screen.findByText(strings.admin.users.saved)).toBeInTheDocument();
  });

  it("surfaces the server validation message without leaving the tab", async () => {
    getByIdMock.mockResolvedValue(apiOk(ALICE));
    updateMock.mockRejectedValue({ code: "unprocessable_entity", message: "invalid pin" });

    renderAdminUserDetail();
    await screen.findByRole("heading", { name: "Alice" });

    fireEvent.click(screen.getByRole("button", { name: strings.admin.users.save }));

    // The server's message (not the generic fallback) is what the admin sees.
    expect(await screen.findByRole("alert")).toHaveTextContent("invalid pin");
    expect(screen.getByRole("button", { name: strings.admin.users.save })).toBeInTheDocument();
  });

  it("lists the user's libraries on the access tab and saves the grants", async () => {
    // Standard (non-admin) account — grants apply to standard users only.
    getByIdMock.mockResolvedValue(apiOk({ ...ALICE, is_admin: false }));
    librariesGetMock.mockResolvedValue(apiOk(["lib-1"]));
    librariesListMock.mockResolvedValue(apiOk([makeLibrary({ id: "lib-1", name: "Movies" })]));
    librariesPutMock.mockResolvedValue(apiOk(undefined));

    renderAdminUserDetail();
    await screen.findByRole("heading", { name: "Alice" });

    fireEvent.click(screen.getByRole("tab", { name: strings.admin.users.libraryAccess }));
    expect(await screen.findByText("Movies")).toBeInTheDocument();

    // Toggle the grant off, then save the empty grant list.
    fireEvent.click(screen.getByRole("switch", { name: "Movies" }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.users.save }));

    await waitFor(() => expect(librariesPutMock).toHaveBeenCalledWith("u-1", { library_ids: [] }));
  });

  it("renders watch totals on the stats tab", async () => {
    getByIdMock.mockResolvedValue(apiOk(ALICE));
    statsGetMock.mockResolvedValue(
      apiOk({
        total_watched_seconds: 36_000,
        total_completed_items: 12,
        total_plays: 20,
        in_progress_items: 3,
        monthly: [
          { month: "2026-07", watched_seconds: 20_000 },
          { month: "2026-06", watched_seconds: 16_000 },
        ],
        library_breakdown: [
          {
            library_id: "lib-1",
            library_name: "Movies",
            watched_seconds: 20_000,
            completed_items: 5,
            plays: 8,
          },
        ],
        top_titles: [
          {
            media_item_id: "item-1",
            title: "Example Title",
            poster_url: null,
            watched_seconds: 20_000,
            plays: 8,
          },
        ],
      }),
    );

    renderAdminUserDetail();
    await screen.findByRole("heading", { name: "Alice" });

    fireEvent.click(screen.getByRole("tab", { name: strings.admin.users.watchStats }));

    expect(await screen.findByText(strings.admin.users.statsTotalWatched)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.users.hours(10))).toBeInTheDocument();
    // Total watches counts plays (rewatches included).
    expect(screen.getByText("20")).toBeInTheDocument();
  });
});
