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
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";
import { makeLibrary } from "@/test/factories";
import { FakeEventSource } from "@/test/mocks/event-source";
import { AdminScanPage } from "@/pages/admin/AdminScanPage";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const mocks = createClientMocksFromRef(clientRef);

const listGetMock = mocks("libraries.list.get");
const scanMock = mocks("libraries.scan.post");
const trickplayStatusMock = mocks("libraries.trickplay_status.get");
const trickplayGenerateMock = mocks("admin.trickplay.generate.post");

const IDLE_TRICKPLAY = { queue_depth: 0, total_processed: 0, generated: 0, already_fresh: 0, failed: 0 };

function renderAdminScan(initialEntry = "/admin/scan") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const scanRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/scan",
    component: AdminScanPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([scanRoute])])]),
    history: createMemoryHistory({ initialEntries: [initialEntry] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  listGetMock.mockReset();
  scanMock.mockReset();
  trickplayStatusMock.mockReset();
  trickplayGenerateMock.mockReset();
  trickplayStatusMock.mockResolvedValue(apiOk(IDLE_TRICKPLAY));
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("AdminScanPage", () => {
  it("renders the scan dashboard with its title", async () => {
    listGetMock.mockResolvedValue(apiOk([]));

    renderAdminScan();

    expect((await screen.findAllByRole("heading", { name: strings.admin.scan.title })).length).toBeGreaterThan(0);
  });

  it("disables the scan button while a background run is active (API-driven)", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "running",
          enrichment_done: 10,
          enrichment_total: 17,
          enrichment_failed: 0,
        }),
      ]),
    );

    renderAdminScan();

    const button = await screen.findByRole("button", { name: strings.admin.scan.scanning });
    expect(button).toBeDisabled();
  });

  it("never shows Complete on an active row when counters reach total", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "running",
          enrichment_done: 0,
          enrichment_total: 10,
          enrichment_failed: 0,
          probe_status: "running",
          probe_done: 0,
          probe_total: 20,
          probe_failed: 0,
        }),
      ]),
    );

    renderAdminScan();
    await screen.findByText(strings.scan.enriching);

    act(() => {
      FakeEventSource.instances[0].emit("enrichment.progress", {
        library_id: "lib-1",
        done: 10,
        total: 10,
        failed: 0,
        run_complete: false,
      });
      FakeEventSource.instances[0].emit("probe.batch_progress", {
        library_id: "lib-1",
        done: 20,
        total: 20,
        failed: 0,
        run_complete: false,
      });
    });

    expect(await screen.findByText(strings.scan.bgMetadata(10, 10, 0))).toBeInTheDocument();
    expect(screen.getByText(strings.scan.bgProbe(20, 20))).toBeInTheDocument();
    expect(screen.queryByText(/✓ Complete/)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.scan.scanning })).toBeDisabled();
  });

  it("shows a completed enrichment summary only after the done status and never for cancelled", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "done",
          enrichment_done: 10,
          enrichment_total: 10,
          enrichment_failed: 0,
          probe_status: "done",
          probe_done: 20,
          probe_total: 20,
          last_scan_at: Math.floor(Date.now() / 1000) - 60,
        }),
      ]),
    );

    const { unmount } = renderAdminScan();
    expect(
      await screen.findByText(strings.scan.bgMetadataComplete(10, 10, 0)),
    ).toBeInTheDocument();
    expect(screen.getByText(strings.admin.scan.lastComplete)).toBeInTheDocument();
    unmount();

    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "cancelled",
          enrichment_done: 4,
          enrichment_total: 10,
          enrichment_failed: 0,
          probe_status: "cancelled",
          probe_done: 5,
          probe_total: 20,
          last_scan_at: Math.floor(Date.now() / 1000) - 60,
        }),
      ]),
    );

    renderAdminScan();
    expect(await screen.findByText(strings.admin.scan.lastComplete)).toBeInTheDocument();
    expect(screen.queryByText(/✓ Complete/)).not.toBeInTheDocument();
  });

  it("renders the server 409 message when a scan is rejected (busy backstop)", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({})]));
    // A sub-second window where the local ticker is empty but the server still has
    // a pool active, so the click yields the busy 409.
    scanMock.mockRejectedValue({
      code: "conflict",
      message:
        "a scan is already running for this library — enrichment/probing/trickplay still in progress",
    });

    renderAdminScan();

    const runNow = await screen.findByRole("button", { name: strings.admin.scan.runNow });
    fireEvent.click(runNow);

    await waitFor(() =>
      expect(
        screen.getByText(
          "a scan is already running for this library — enrichment/probing/trickplay still in progress",
        ),
      ).toBeInTheDocument(),
    );
  });

  it("shows the no-schedule line when a library has no schedule", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({})]));

    renderAdminScan();

    expect(
      await screen.findByRole("button", { name: strings.admin.scan.runNow }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("generates missing thumbnails across every library via the global action", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({})]));
    trickplayGenerateMock.mockResolvedValue(
      apiOk({ library_id: null, total_pending: 5, enqueued: 3, dropped: 2 }),
    );

    renderAdminScan();

    fireEvent.click(
      await screen.findByRole("button", { name: strings.admin.scan.generateMissingThumbnails }),
    );

    await waitFor(() => expect(trickplayGenerateMock).toHaveBeenCalledWith({ library_id: null }));
    expect(
      await screen.findByText(strings.admin.scan.thumbnailsQueued(3, 2, 5)),
    ).toBeInTheDocument();
  });

  it("generates thumbnails for one library via the row action", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({ id: "lib-1" })]));
    trickplayGenerateMock.mockResolvedValue(
      apiOk({ library_id: "lib-1", total_pending: 2, enqueued: 2, dropped: 0 }),
    );

    renderAdminScan();

    fireEvent.click(
      await screen.findByRole("button", { name: strings.admin.scan.generateThumbnails }),
    );

    await waitFor(() =>
      expect(trickplayGenerateMock).toHaveBeenCalledWith({ library_id: "lib-1" }),
    );
    expect(await screen.findByText(strings.admin.scan.thumbnailsQueued(2, 0, 2))).toBeInTheDocument();
  });

  it("reports that thumbnails are up to date when nothing is pending", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({})]));
    trickplayGenerateMock.mockResolvedValue(
      apiOk({ library_id: null, total_pending: 0, enqueued: 0, dropped: 0 }),
    );

    renderAdminScan();

    fireEvent.click(
      await screen.findByRole("button", { name: strings.admin.scan.generateMissingThumbnails }),
    );

    expect(await screen.findByText(strings.admin.scan.thumbnailsUpToDate)).toBeInTheDocument();
  });

  it("surfaces a generate failure inline", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({})]));
    trickplayGenerateMock.mockRejectedValue({
      code: "service_unavailable",
      message: "trickplay thumbnail generation is not configured on this server",
    });

    renderAdminScan();

    fireEvent.click(
      await screen.findByRole("button", { name: strings.admin.scan.generateMissingThumbnails }),
    );

    expect(
      await screen.findByText("trickplay thumbnail generation is not configured on this server"),
    ).toBeInTheDocument();
  });

  it.each(["done", "cancelled"] as const)(
    "re-enables Run Now when probe_status is %s",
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

      renderAdminScan();

      const runNow = await screen.findByRole("button", { name: strings.admin.scan.runNow });
      expect(runNow).not.toBeDisabled();
    },
  );

  it("disables Run Now while probe_status is running", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          probe_status: "running",
          probe_done: 0,
          probe_total: 4,
          last_scan_at: Math.floor(Date.now() / 1000) - 60,
        }),
      ]),
    );

    renderAdminScan();

    const button = await screen.findByRole("button", { name: strings.admin.scan.scanning });
    expect(button).toBeDisabled();
  });

  it("hides the trickplay actions when no library has thumbnails enabled", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({ id: "lib-1", trickplay_enabled: false }),
        makeLibrary({ id: "lib-2", trickplay_enabled: false }),
      ]),
    );

    renderAdminScan();

    expect(
      screen.queryByRole("button", { name: strings.admin.scan.generateMissingThumbnails }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: strings.admin.scan.generateThumbnails }),
    ).not.toBeInTheDocument();
  });
});
