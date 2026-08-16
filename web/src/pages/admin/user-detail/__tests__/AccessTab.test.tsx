import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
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
import { makeLibrary, makeUser } from "@/test/factories";
import { AccessTab } from "../AccessTab";
import { adminUserKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const librariesListMock = mocks("libraries.list.get");
const librariesGetMock = mocks("users.libraries.get");
const librariesPutMock = mocks("users.libraries.put");

const MOVIES = makeLibrary({ id: "lib-1", name: "Movies" });
const TV = makeLibrary({ id: "lib-2", name: "TV Shows" });
/** A standard (non-admin) user — grants apply to standard accounts. */
const STANDARD_USER = makeUser({ id: "u-1", username: "sam", is_admin: false });

/** Render AccessTab and keep the QueryClient so the test can force a grants
 *  refetch mid-save. `structuralSharing: false` makes every refetch deliver a
 *  fresh `data` reference — the seed effect re-runs, which is exactly the
 *  condition the draft-clobber guard must survive (a deep-equal refetch would
 *  be deduped and never exercise the effect). */
function renderAccessTab() {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: {
        retry: false,
        structuralSharing: false,
      },
    },
  });
  const rootRoute = createRootRoute({ component: Outlet });
  const accessRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/access",
    component: () => <AccessTab userId="u-1" user={STANDARD_USER} />,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([accessRoute]),
    history: createMemoryHistory({ initialEntries: ["/access"] }),
  });
  const result = render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return { queryClient, ...result };
}

beforeEach(() => {
  librariesListMock.mockReset();
  librariesGetMock.mockReset();
  librariesPutMock.mockReset();
  // Fresh array per call so a refetch always changes the data reference.
  librariesGetMock.mockImplementation(() => Promise.resolve(apiOk(["lib-1"])));
});

describe("AccessTab", () => {
  it("shows the admin note instead of the toggle list for admin accounts", async () => {
    const admin = makeUser({ id: "u-admin", username: "root", is_admin: true });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const rootRoute = createRootRoute({ component: Outlet });
    const accessRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: "/access-admin",
      component: () => <AccessTab userId="u-admin" user={admin} />,
    });
    const router = createRouter({
      routeTree: rootRoute.addChildren([accessRoute]),
      history: createMemoryHistory({ initialEntries: ["/access-admin"] }),
    });
    render(
      <QueryClientProvider client={queryClient}>
        <RouterProvider router={router} />
      </QueryClientProvider>,
    );

    expect(await screen.findByText(strings.admin.users.adminSeesAllLibraries)).toBeInTheDocument();
    expect(screen.queryByRole("switch")).not.toBeInTheDocument();
  });

  it("disables the switches and save button while a grants save is pending", async () => {
    librariesListMock.mockResolvedValue(apiOk([MOVIES, TV]));
    librariesPutMock.mockImplementation(() => new Promise(() => {}));

    renderAccessTab();

    // Wait for the server grants to seed the draft (Movies checked).
    await waitFor(() =>
      expect(screen.getByRole("switch", { name: "Movies" })).toHaveAttribute("aria-checked", "true"),
    );

    fireEvent.click(screen.getByRole("switch", { name: "TV Shows" }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.users.save }));

    await waitFor(() => expect(screen.getByRole("switch", { name: "Movies" })).toBeDisabled());
    expect(screen.getByRole("switch", { name: "TV Shows" })).toBeDisabled();
    expect(screen.getByRole("button", { name: strings.admin.users.saving })).toBeDisabled();
  });

  it("keeps a toggled switch when grants refetch while a save is pending", async () => {
    librariesListMock.mockResolvedValue(apiOk([MOVIES, TV]));
    librariesPutMock.mockImplementation(() => new Promise(() => {}));

    const { queryClient } = renderAccessTab();

    await waitFor(() =>
      expect(screen.getByRole("switch", { name: "Movies" })).toHaveAttribute("aria-checked", "true"),
    );

    fireEvent.click(screen.getByRole("switch", { name: "TV Shows" }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.users.save }));
    await waitFor(() => expect(screen.getByRole("switch", { name: "TV Shows" })).toBeDisabled());

    // The grants query refetches mid-save and the server snapshot still only
    // grants Movies. The draft must survive the refetch — the toggled switch
    // stays on (ADR-042: no prop-sync effects for editable state).
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: adminUserKeys.settings("u-1") });
    });

    expect(screen.getByRole("switch", { name: "TV Shows" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("switch", { name: "Movies" })).toHaveAttribute("aria-checked", "true");
  });
});
