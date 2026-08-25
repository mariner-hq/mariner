import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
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
import type { components } from "@/types/api";

type ScanScheduleResponse = components["schemas"]["ScanScheduleResponse"];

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
const schedulesGetMock = mocks("libraries.scan_schedules.get");
const schedulePutMock = mocks("libraries.schedule.put");
const trickplayStatusMock = mocks("libraries.trickplay_status.get");
const trickplayGenerateMock = mocks("admin.trickplay.generate.post");

const IDLE_TRICKPLAY = { queue_depth: 0, total_processed: 0, generated: 0, already_fresh: 0, failed: 0 };

const SCHEDULE: ScanScheduleResponse = {
  id: "sched-1",
  library_id: "lib-1",
  enabled: true,
  interval_minutes: 60,
  created_at: 0,
  updated_at: 0,
};

function renderAdminScan(initialEntry = "/admin/scan") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  // Mirrors admin.routes.ts — the route validates the deep-link search so
  // `useSearch({ from: ... })` resolves typed params.
  const scanRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/scan",
    validateSearch: (search: Record<string, unknown>) => ({
      library: typeof search.library === "string" ? search.library : undefined,
      // The default search parser turns `?schedule=1` into the number 1, and
      // validateSearch runs twice (raw then already-validated) — accept all
      // three forms so the validator is idempotent.
      schedule: search.schedule === 1 || search.schedule === "1" || search.schedule === true,
    }),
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
  schedulesGetMock.mockReset();
  schedulePutMock.mockReset();
  trickplayStatusMock.mockReset();
  trickplayGenerateMock.mockReset();
  schedulesGetMock.mockResolvedValue(apiOk([]));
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

  it("renders the server 409 message when a scan is rejected (busy backstop)", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({})]));
    // A sub-second cold-mount window where the ticker is empty but the server
    // still has a pool active → the click yields the busy 409.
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

    expect(await screen.findByText(strings.admin.schedules.never)).toBeInTheDocument();
  });

  it("shows the interval label when a schedule exists", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({})]));
    schedulesGetMock.mockResolvedValue(apiOk([SCHEDULE]));

    renderAdminScan();

    expect(
      await screen.findByText(strings.admin.schedules.everyLabel(strings.admin.schedules.hour1)),
    ).toBeInTheDocument();
    expect(screen.queryByText(strings.admin.schedules.never)).not.toBeInTheDocument();
  });

  it("saves a schedule through the dialog", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({})]));
    schedulePutMock.mockResolvedValue(apiOk(SCHEDULE));

    renderAdminScan();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.schedules.title }));
    const dialog = screen.getByRole("dialog", { name: /Schedule/ });

    fireEvent.change(within(dialog).getByLabelText(strings.admin.schedules.every), { target: { value: "60" } });
    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.schedules.save }));

    await waitFor(() =>
      expect(schedulePutMock).toHaveBeenCalledWith("lib-1", { interval_minutes: 60, enabled: true }),
    );
  });

  it("auto-opens the schedule dialog from the libraries deep link", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({})]));
    schedulesGetMock.mockResolvedValue(apiOk([]));

    renderAdminScan("/admin/scan?library=lib-1&schedule=1");

    expect(await screen.findByRole("dialog", { name: /Schedule/ })).toBeInTheDocument();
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
