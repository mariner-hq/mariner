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

  it("shows only the last-scan summary once enrichment is done (server authority, no SSE)", async () => {
    // With no SSE at all, the card must converge from the libraries response:
    // a completed run collapses to the relative-time last-scan summary, since
    // the "N processed" recount is live-only.
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "done",
          enrichment_done: 17,
          enrichment_total: 17,
          enrichment_failed: 4,
          last_scan_at: Math.floor(Date.now() / 1000) - 120,
        }),
      ]),
    );

    renderAdminLibraries();

    expect(await screen.findByText(/Last scan/)).toBeInTheDocument();
    expect(
      screen.queryByText(strings.scan.bgMetadataComplete(17, 17, 4)),
    ).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.cardMenu("Movies") }));
    expect(screen.getByRole("menuitem", { name: strings.admin.scan.runNow })).not.toBeDisabled();
  });

  it("renders a generic enriching line while enrichment is running (no live tick yet) and disables the Scan item", async () => {
    // The persisted snapshot is done=0 during a run, so the card must not show
    // "0 processed" — it shows a generic label until the first SSE tick.
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "running",
          enrichment_done: 0,
          enrichment_total: 17,
          enrichment_failed: 0,
        }),
      ]),
    );

    renderAdminLibraries();

    expect(await screen.findByText(strings.scan.enriching)).toBeInTheDocument();
    expect(screen.queryByText(strings.scan.bgMetadata(0, 17, 0))).not.toBeInTheDocument();
    // The processing line replaces the last-scan summary — never both at once.
    expect(screen.queryByText(strings.admin.libraries.neverScanned)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.cardMenu("Movies") }));
    expect(screen.getByRole("menuitem", { name: strings.admin.scan.scanning })).toBeDisabled();
  });

  it("shows live enrichment counters once the SSE ticker reports progress", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "running",
          enrichment_done: 0,
          enrichment_total: 17,
          enrichment_failed: 0,
        }),
      ]),
    );

    renderAdminLibraries();

    expect(await screen.findByText(strings.scan.enriching)).toBeInTheDocument();

    emitScan("enrichment.progress", {
      library_id: "lib-1",
      done: 5,
      total: 17,
      failed: 1,
    });
    expect(await screen.findByText(strings.scan.bgMetadata(5, 17, 1))).toBeInTheDocument();
  });

  it("renders the generic enriching line for a show-only run (total=0)", async () => {
    // A show-only run has enrichment_total=0, so an item-counter line would mislead.
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "running",
          enrichment_done: 0,
          enrichment_total: 0,
          enrichment_failed: 0,
        }),
      ]),
    );

    renderAdminLibraries();

    expect(await screen.findByText(strings.scan.enriching)).toBeInTheDocument();
    expect(screen.queryByText(strings.scan.bgMetadata(0, 0, 0))).not.toBeInTheDocument();
  });

  it("shows the episodes-written line for a show-first (TV) run once the ticker reports it", async () => {
    // A TV library enqueues zero episode tasks, so episodes_written is the live signal.
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "running",
          enrichment_done: 0,
          enrichment_total: 0,
          enrichment_failed: 0,
        }),
      ]),
    );

    renderAdminLibraries();

    // Before the first tick: generic label.
    expect(await screen.findByText(strings.scan.enriching)).toBeInTheDocument();

    emitScan("enrichment.progress", {
      library_id: "lib-1",
      done: 0,
      total: 0,
      failed: 0,
      episodes_written: 3,
    });
    expect(await screen.findByText(strings.scan.bgEpisodes(3))).toBeInTheDocument();
    expect(screen.queryByText(strings.scan.bgMetadata(0, 0, 0))).not.toBeInTheDocument();
  });

  it("never renders Complete while a running pool's counters reach total", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "running",
          enrichment_done: 0,
          enrichment_total: 17,
          enrichment_failed: 0,
          probe_status: "running",
          probe_done: 0,
          probe_total: 15,
        }),
      ]),
    );

    renderAdminLibraries();
    await screen.findByText(strings.scan.enriching);

    emitScan("enrichment.progress", {
      library_id: "lib-1",
      done: 17,
      total: 17,
      failed: 0,
      run_complete: false,
    });
    emitScan("probe.batch_progress", {
      library_id: "lib-1",
      done: 15,
      total: 15,
      failed: 0,
      run_complete: false,
    });

    expect(await screen.findByText(strings.scan.bgMetadata(17, 17, 0))).toBeInTheDocument();
    expect(screen.getByText(strings.scan.bgProbe(15, 15))).toBeInTheDocument();
    expect(screen.queryByText(/✓ Complete/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.cardMenu("Movies") }));
    expect(screen.getByRole("menuitem", { name: strings.admin.scan.scanning })).toBeDisabled();
  });

  it("shows only the last-scan line once a show-first (TV) run completes", async () => {
    // A finished TV run persisted episodes_written, but the completed state is
    // live-only — the card collapses to the last-scan line.
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "done",
          enrichment_done: 0,
          enrichment_total: 0,
          enrichment_failed: 0,
          enrichment_episodes_written: 100,
          last_scan_at: Math.floor(Date.now() / 1000) - 60,
        }),
      ]),
    );

    renderAdminLibraries();

    expect(await screen.findByText(/Last scan/)).toBeInTheDocument();
    expect(
      screen.queryByText(strings.scan.bgEpisodesComplete(100)),
    ).not.toBeInTheDocument();
  });

  it("renders enrichment and probe lines additively when both pools run", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "running",
          enrichment_done: 0,
          enrichment_total: 17,
          enrichment_failed: 0,
          probe_status: "running",
          probe_done: 0,
          probe_total: 15,
        }),
      ]),
    );

    renderAdminLibraries();

    expect(await screen.findByText(strings.scan.enriching)).toBeInTheDocument();
    expect(screen.getByText(strings.scan.probing)).toBeInTheDocument();
  });

  it("shows only the still-running probe line once enrichment finishes", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "done",
          enrichment_done: 17,
          enrichment_total: 17,
          enrichment_failed: 4,
          probe_status: "running",
          probe_done: 0,
          probe_total: 15,
          last_scan_at: Math.floor(Date.now() / 1000) - 60,
        }),
      ]),
    );

    renderAdminLibraries();

    // Probe is still running, so the card shows the processing line and must
    // NOT show the "Last scan" summary at the same time.
    expect(await screen.findByText(strings.scan.probing)).toBeInTheDocument();
    expect(screen.queryByText(strings.scan.bgMetadataComplete(17, 17, 4))).not.toBeInTheDocument();
    expect(screen.queryByText(/Last scan/)).not.toBeInTheDocument();
  });

  it("falls through to the last-scan summary when a done(0,0,0) run finished", async () => {
    // A show-only run completes as done(0,0,0): show the last-scan summary,
    // not an empty pool section.
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "done",
          enrichment_done: 0,
          enrichment_total: 0,
          enrichment_failed: 0,
          last_scan_at: Math.floor(Date.now() / 1000) - 120,
        }),
      ]),
    );

    renderAdminLibraries();

    expect(await screen.findByText(/Last scan/)).toBeInTheDocument();
  });

  it.each(["done", "cancelled"] as const)(
    "re-enables Run Now after a partial probe run marked %s",
    async (status) => {
      listGetMock.mockResolvedValue(
        apiOk([
          makeLibrary({
            probe_status: status,
            probe_done: 2,
            probe_total: 2,
            probe_failed: 0,
            last_scan_at: Math.floor(Date.now() / 1000) - 60,
          }),
        ]),
      );

      renderAdminLibraries();
      await screen.findByRole("heading", { name: "Movies" });
      expect(screen.queryByText(strings.scan.probing)).not.toBeInTheDocument();

      fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.cardMenu("Movies") }));
      expect(screen.getByRole("menuitem", { name: strings.admin.scan.runNow })).not.toBeDisabled();
    },
  );

  it("disables Run Now while probe work is running", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          probe_status: "running",
          probe_done: 1,
          probe_total: 5,
        }),
      ]),
    );

    renderAdminLibraries();
    expect(await screen.findByText(strings.scan.probing)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.cardMenu("Movies") }));
    expect(screen.getByRole("menuitem", { name: strings.admin.scan.scanning })).toBeDisabled();
  });

  it("confirms deletion before removing a library", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({ item_count: 3 })]));
    deleteMock.mockResolvedValue(apiOk(undefined));

    renderAdminLibraries();
    await screen.findByRole("heading", { name: "Movies" });

    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.cardMenu("Movies") }));
    fireEvent.click(screen.getByRole("menuitem", { name: strings.admin.libraries.delete }));

    expect(screen.getByRole("dialog", { name: strings.admin.libraries.deleteTitle })).toBeInTheDocument();
    expect(screen.getByText(strings.admin.libraries.deleteBody)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.delete }));
    await waitFor(() => expect(deleteMock).toHaveBeenCalledWith("lib-1"));
  });

  it("renders the empty state when no libraries exist", async () => {
    listGetMock.mockResolvedValue(apiOk([]));

    renderAdminLibraries();

    expect(await screen.findByText(strings.admin.libraries.emptyTitle)).toBeInTheDocument();
  });
});
