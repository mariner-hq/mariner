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
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { AdminOverviewPage } from "@/pages/admin/AdminOverviewPage";
import { eventLabel } from "@/lib/events";
import { formatBytes } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type SystemInfoResponse = components["schemas"]["SystemInfoResponse"];
type StorageResponse = components["schemas"]["StorageResponse"];
type ActivityFeedResponse = components["schemas"]["ActivityFeedResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const infoMock = mocks("system.info.get");
const storageMock = mocks("system.storage.get");
const activityMock = mocks("events.activity_feed.get");

const INFO: SystemInfoResponse = {
  version: "0.1.0",
  server_name: "Mariner",
  os: "Linux",
  arch: "x86_64",
  hostname: "server-1",
  uptime_seconds: 3_600,
  oidc: null,
  counts: {
    libraries: 4,
    items: 42,
    missing_items: 7,
    shows: 17,
    movies: 25,
    users: 8,
    active_sessions: 3,
    active_downloads: 5,
    total_media_bytes: 1_000,
    missing_metadata: 6,
    needs_review: 2,
    fallback_items: 1,
  },
};

const STORAGE: StorageResponse = {
  libraries: [
    { library_id: "lib-1", name: "Movies", item_count: 10, present_bytes: 600, missing_count: 0, library_type: "movie" },
    { library_id: "lib-2", name: "TV", item_count: 10, present_bytes: 400, missing_count: 0, library_type: "tv" },
  ],
  caches: [{ name: "downloads", path: "/var/lib/mariner/downloads", bytes: 500 }],
  data_dir: { path: "/var/lib/mariner", total_bytes: 100_000, free_bytes: 40_000, used_bytes: 60_000 },
  total_present_bytes: 1_000,
  total_missing_items: 0,
};

const ACTIVITY: ActivityFeedResponse = {
  items: [
    { id: "ev-1", event_name: "library.scanned", event_data: {}, created_at: 1_700_000_000 },
    { id: "ev-2", event_name: "stream.started", event_data: {}, created_at: 1_700_000_000 },
  ],
  total: 2,
};

function renderAdminOverview() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const adminRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin", component: AdminOverviewPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([adminRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  infoMock.mockReset();
  storageMock.mockReset();
  activityMock.mockReset();
});

describe("AdminOverviewPage", () => {
  it("shows the skeleton while the dashboard queries are pending", async () => {
    infoMock.mockImplementation(() => new Promise(() => {}));
    storageMock.mockImplementation(() => new Promise(() => {}));
    activityMock.mockImplementation(() => new Promise(() => {}));

    renderAdminOverview();

    // Page chrome is up, but no error and no dashboard content yet.
    await screen.findByRole("heading", { name: strings.admin.title });
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.queryByText(strings.admin.overviewReal.system)).not.toBeInTheDocument();
    expect(screen.queryByText(strings.admin.overviewReal.recentActivity)).not.toBeInTheDocument();
  });

  it("renders the live dashboard: system card, stat tiles, storage card, and recent activity", async () => {
    infoMock.mockResolvedValue(apiOk(INFO));
    storageMock.mockResolvedValue(apiOk(STORAGE));
    activityMock.mockResolvedValue(apiOk(ACTIVITY));
    renderAdminOverview();

    // System card rows from the API.
    expect(await screen.findByText("Mariner")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.overviewReal.serverName)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.overviewReal.version)).toBeInTheDocument();
    expect(screen.getByText("0.1.0")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.overviewReal.uptime)).toBeInTheDocument();

    // Stat tiles: row 1 (media counts) and row 2 (account + health counts).
    // "Libraries" / "Users" also appear in the admin nav, so match by role
    // count where the tile label collides.
    expect(screen.getAllByText(strings.admin.overviewReal.statLibraries).length).toBeGreaterThan(0);
    expect(screen.getByText("4")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.overviewReal.statMediaItems)).toBeInTheDocument();
    expect(screen.getByText("42")).toBeInTheDocument();
    // "TV shows" / "Movies" labels also appear on the storage card's
    // per-type lines — match by presence.
    expect(screen.getAllByText(strings.admin.overviewReal.statShows).length).toBeGreaterThan(0);
    expect(screen.getByText("17")).toBeInTheDocument();
    expect(screen.getAllByText(strings.admin.overviewReal.statMovies).length).toBeGreaterThan(0);
    expect(screen.getByText("25")).toBeInTheDocument();
    expect(screen.getAllByText(strings.admin.overviewReal.statUsers).length).toBeGreaterThan(0);
    expect(screen.getByText("8")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.overviewReal.statSessions)).toBeInTheDocument();
    expect(screen.getByText("3")).toBeInTheDocument();
    // The health tile is the merged "Unresolved metadata" one (missing
    // metadata + awaiting match), mirroring the health page.
    expect(screen.getByText(strings.admin.overviewReal.statUnresolvedMetadata)).toBeInTheDocument();
    expect(screen.getByText("7")).toBeInTheDocument(); // 6 missing + 1 fallback
    expect(screen.getByText(strings.admin.overviewReal.statNeedsReview)).toBeInTheDocument();
    expect(screen.getByText("2")).toBeInTheDocument();

    // Storage card: media library total, per-type lines, and the disk bar.
    expect(screen.getByRole("heading", { name: strings.admin.overviewReal.storage })).toBeInTheDocument();
    // "Media library: 1 KB" is one paragraph — match the label with a regex.
    expect(screen.getByText(new RegExp(strings.admin.overviewReal.mediaLibrary))).toBeInTheDocument();
    expect(screen.getByText(formatBytes(1_000))).toBeInTheDocument();
    expect(screen.getByText(strings.admin.storageReal.usedLabel(formatBytes(60_000)))).toBeInTheDocument();
    expect(screen.getByText(strings.admin.storageReal.freeLabel(formatBytes(40_000)))).toBeInTheDocument();
    expect(screen.getByRole("progressbar")).toBeInTheDocument();

    // Recent activity shows the human-readable labels, not raw event names.
    expect(screen.getByText(strings.admin.overviewReal.recentActivity)).toBeInTheDocument();
    expect(screen.getByText(eventLabel("library.scanned"))).toBeInTheDocument();
    expect(screen.getByText(eventLabel("stream.started"))).toBeInTheDocument();
    expect(screen.queryByText("library.scanned")).not.toBeInTheDocument();
  });

  it("shows the error state with a retry action when system info fails", async () => {
    infoMock.mockResolvedValue({
      data: undefined,
      error: { code: "internal", message: "database unavailable" },
      response: new Response(),
    });
    storageMock.mockResolvedValue(apiOk(STORAGE));
    activityMock.mockResolvedValue(apiOk(ACTIVITY));

    renderAdminOverview();

    expect(await screen.findByRole("alert")).toHaveTextContent(strings.error.generic);
    expect(screen.getByRole("button", { name: strings.error.retry })).toBeInTheDocument();

    // Retry re-runs the failed query.
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    await waitFor(() => expect(infoMock).toHaveBeenCalledTimes(2));
  });

  it("refetches storage and activity every 30s (visibility-aware interval)", async () => {
    vi.useFakeTimers();
    try {
      infoMock.mockResolvedValue(apiOk(INFO));
      storageMock.mockResolvedValue(apiOk(STORAGE));
      activityMock.mockResolvedValue(apiOk(ACTIVITY));
      renderAdminOverview();

      await vi.waitFor(() => expect(screen.getByText("Mariner")).toBeInTheDocument());
      expect(storageMock).toHaveBeenCalledTimes(1);
      expect(activityMock).toHaveBeenCalledTimes(1);

      // The page-level 30s interval lives on the queries now — TanStack
      // pauses it while the tab is unfocused and refetches on focus.
      await vi.advanceTimersByTimeAsync(30_000);
      expect(storageMock).toHaveBeenCalledTimes(2);
      expect(activityMock).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
    }
  });
});
