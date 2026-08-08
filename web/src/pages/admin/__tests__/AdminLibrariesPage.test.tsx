import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AdminLibrariesPage } from "../AdminLibrariesPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";
import { FakeEventSource } from "@/test/mocks/event-source";
import { makeLibrary } from "@/test/factories";

vi.mock("@/lib/client", () => ({
  client: {
    libraries: {
      list: { get: vi.fn() },
      scan: { post: vi.fn(), cancel: { post: vi.fn() } },
      deleteById: { delete: vi.fn() },
    },
  },
}));

import { client } from "@/lib/client";

const listGetMock = vi.mocked(client.libraries.list.get);
const scanMock = vi.mocked(client.libraries.scan.post);
const deleteMock = vi.mocked(client.libraries.deleteById.delete);

let view: ReturnType<typeof renderWithProvider> | undefined;

function renderAdminLibraries() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const librariesRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/libraries",
    component: AdminLibrariesPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([librariesRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/libraries"] }),
  });
  view = renderWithProvider(<RouterProvider router={router} />);
  return router;
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  listGetMock.mockReset();
  scanMock.mockReset();
  deleteMock.mockReset();
});

afterEach(() => {
  view?.unmount();
  view = undefined;
  vi.unstubAllGlobals();
});

function emitScan(name: string, payload: Record<string, unknown>): void {
  act(() => {
    FakeEventSource.instances[0].emit(name, payload);
  });
}

describe("AdminLibrariesPage", () => {
  it("renders library cards with name, type badge, path, count and scan status", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({ item_count: 3 })]));

    renderAdminLibraries();

    expect(await screen.findByRole("heading", { name: strings.admin.nav.libraries })).toBeInTheDocument();
    expect(await screen.findByRole("heading", { name: "Movies" })).toBeInTheDocument();
    expect(screen.getByText("/media/movies")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.itemsCount(3))).toBeInTheDocument();
    expect(screen.getByText(strings.admin.libraries.neverScanned)).toBeInTheDocument();
  });

  it("shows the relative last-scan line when the library was scanned", async () => {
    listGetMock.mockResolvedValue(
      apiOk([makeLibrary({ last_scan_at: Math.floor(Date.now() / 1000) - 120 })]),
    );

    renderAdminLibraries();

    expect(await screen.findByText(/Last scan/)).toBeInTheDocument();
  });

  it("starts a scan from the card menu and shows live progress", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({ item_count: 3 })]));
    scanMock.mockResolvedValue(apiOk({ library_id: "lib-1" }));

    renderAdminLibraries();
    await screen.findByRole("heading", { name: "Movies" });

    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.cardMenu("Movies") }));
    fireEvent.click(screen.getByRole("menuitem", { name: strings.admin.scan.runNow }));

    await waitFor(() => expect(scanMock).toHaveBeenCalledWith("lib-1"));

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.walk_progress", { library_id: "lib-1", files_found: 12 });
    expect(screen.getByText(strings.admin.libraries.scanning)).toBeInTheDocument();
  });

  it("confirms deletion before removing a library", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({ item_count: 3 })]));
    deleteMock.mockResolvedValue(apiOk(undefined));

    renderAdminLibraries();
    await screen.findByRole("heading", { name: "Movies" });

    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.cardMenu("Movies") }));
    fireEvent.click(screen.getByRole("menuitem", { name: strings.admin.users.delete }));

    expect(screen.getByRole("dialog", { name: strings.admin.libraries.deleteTitle })).toBeInTheDocument();
    expect(screen.getByText(strings.admin.libraries.deleteBody)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.users.delete }));
    await waitFor(() => expect(deleteMock).toHaveBeenCalledWith("lib-1"));
  });

  it("renders the empty state when no libraries exist", async () => {
    listGetMock.mockResolvedValue(apiOk([]));

    renderAdminLibraries();

    expect(await screen.findByText(strings.admin.libraries.emptyTitle)).toBeInTheDocument();
  });
});
