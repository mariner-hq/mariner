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
import { AdminHealthPage } from "@/pages/admin/AdminHealthPage";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type HealthReportResponse = components["schemas"]["HealthReportResponse"];
type PendingEnrichmentPageResponse = components["schemas"]["PendingEnrichmentPageResponse"];
type PendingRow = components["schemas"]["PendingEnrichmentRowResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const healthGetMock = mocks("admin.health.get");
const pendingGetMock = mocks("enrichment.admin.pending.get");
const providersGetMock = mocks("admin.metadata.providers.get");
const enqueueMock = mocks("enrichment.admin.list.post");
const showEnrichMock = mocks("shows.enrich.post");

const REPORT: HealthReportResponse = {
  summary: "attention",
  checked_at: 1_700_000_000,
  missing: {
    count: 1,
    items: [{ id: "missing-1", path: "/media/movies/Gone.mkv", title: "Gone", reason: "missing" }],
  },
  needs_review: { items: { count: 0, items: [] }, shows: { count: 0, items: [] } },
  fallback: { items: { count: 0, items: [] }, shows: { count: 0, items: [] } },
  unmatched: { items: { count: 0, items: [] }, shows: { count: 0, items: [] } },
  missing_metadata: { items: { count: 0, items: [] }, shows: { count: 0, items: [] } },
  collisions: { count: 0, truncated: false, items: [] },
  episode_gaps: { count: 0, truncated: false, shows: [] },
  libraries: [
    {
      library_id: "lib-1",
      name: "Movies",
      scan_status: "idle",
      enrichment_status: "done",
      enrichment_done: 10,
      enrichment_total: 10,
      enrichment_failed: 0,
      probe_status: "done",
      probe_done: 5,
      probe_total: 5,
      probe_failed: 0,
    },
    {
      library_id: "lib-2",
      name: "TV",
      scan_status: "idle",
      enrichment_status: "idle",
      enrichment_done: 0,
      enrichment_total: 0,
      enrichment_failed: 0,
      probe_status: "idle",
      probe_done: 0,
      probe_total: 0,
      probe_failed: 0,
    },
  ],
};

const MOVIE_ROW: PendingRow = {
  id: "movie-1",
  kind: "item",
  title: "Example Title",
  path: "/movies/Example Title (2010).mkv",
  library_id: "lib-1",
  library_name: "Movies",
  media_type: "movie",
  bucket: "missing",
  reason: null,
};
const FALLBACK_ROW: PendingRow = {
  id: "movie-2",
  kind: "item",
  title: "Fallback Title",
  path: "/movies/Fallback.mkv",
  library_id: "lib-1",
  library_name: "Movies",
  media_type: "movie",
  bucket: "fallback",
  reason: null,
};
const SHOW_ROW: PendingRow = {
  id: "show-1",
  kind: "show",
  title: "Example Show",
  path: null,
  library_id: "lib-2",
  library_name: "TV",
  media_type: "tv",
  bucket: "needs_review",
  reason: "missing poster · 2 episodes without metadata",
};

const PENDING_PAGE: PendingEnrichmentPageResponse = {
  total: 3,
  page: 1,
  limit: 25,
  rows: [MOVIE_ROW, FALLBACK_ROW, SHOW_ROW],
};

function renderAdminHealth() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const healthRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/health", component: AdminHealthPage });
  const queueRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/queue",
    component: () => <div>Queue</div>,
  });
  const itemRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/item/$id",
    component: () => <div>Item</div>,
  });
  const showRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/show/$id",
    component: () => <div>Show</div>,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      authGuardRoute.addChildren([
        shellRoute.addChildren([healthRoute, queueRoute, itemRoute, showRoute]),
      ]),
    ]),
    history: createMemoryHistory({ initialEntries: ["/admin/health"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  healthGetMock.mockReset();
  pendingGetMock.mockReset();
  providersGetMock.mockReset();
  enqueueMock.mockReset();
  showEnrichMock.mockReset();
  showEnrichMock.mockResolvedValue(apiOk({ job_id: "job-1" }));
  healthGetMock.mockResolvedValue(apiOk(REPORT));
  providersGetMock.mockResolvedValue(
    apiOk({ names: ["TMDb", "TVDB"], defaults: { movie: "TMDb", tv: "TVDB" } }),
  );
  pendingGetMock.mockImplementation((query: { type?: string }) => {
    if (query.type === "tv") {
      return Promise.resolve(apiOk({ ...PENDING_PAGE, total: 1, rows: [SHOW_ROW] }));
    }
    return Promise.resolve(apiOk(PENDING_PAGE));
  });
  enqueueMock.mockResolvedValue(apiOk({ job_id: "job-1" }));
});

describe("AdminHealthPage", () => {
  it("renders the summary, unified table, reasons and pipeline status", async () => {
    renderAdminHealth();

    expect(await screen.findByRole("heading", { name: strings.admin.healthReal.title })).toBeInTheDocument();
    expect(await screen.findByText(strings.admin.healthReal.attention)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.needsReview })).toBeInTheDocument();
    expect(await screen.findByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText("/movies/Example Title (2010).mkv")).toBeInTheDocument();
    expect(screen.getByText("missing poster · 2 episodes without metadata")).toBeInTheDocument();
    expect(screen.getByText("Example Show")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.missing)).toBeInTheDocument();
    expect(screen.getByText("Gone")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.remove })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.browse.filtersTitle })).toBeInTheDocument();
  });

  it("opens the aggregate unmatched count in the paginated queue", async () => {
    healthGetMock.mockResolvedValue(apiOk({
      ...REPORT,
      unmatched: { items: { count: 2, items: [] }, shows: { count: 1, items: [] } },
    }));
    renderAdminHealth();
    fireEvent.click(await screen.findByRole("button", { name: strings.admin.healthReal.unmatchedCount(3) }));
    await waitFor(() => expect(pendingGetMock).toHaveBeenLastCalledWith(
      expect.objectContaining({ bucket: "unmatched", page: 1 }),
    ));
  });

  it("filters the pending table and resets to the first page", async () => {
    renderAdminHealth();
    await screen.findByText("Example Title");

    fireEvent.click(screen.getByRole("button", { name: strings.browse.filtersTitle }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.filters.tvShows }));
    fireEvent.click(screen.getByRole("button", { name: strings.browse.filterUnmatched }));

    await waitFor(() =>
      expect(pendingGetMock).toHaveBeenLastCalledWith(
        expect.objectContaining({ type: "tv", bucket: "unmatched", page: 1, limit: 25 }),
      ),
    );
    expect(await screen.findByText("Example Show")).toBeInTheDocument();
    expect(screen.queryByText("Example Title")).not.toBeInTheDocument();
  });

  it("selects rows and queues an auto-match for the selection", async () => {
    renderAdminHealth();
    await screen.findByText("Example Title");

    fireEvent.click(screen.getByRole("checkbox", { name: "Example Title" }));
    expect(await screen.findByText(strings.admin.healthReal.bulk.selected(1))).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.bulk.autoMatchSelected }));
    expect(await screen.findByText(strings.admin.healthReal.autoMatch.selectedTitle)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.autoMatch.confirm }));

    await waitFor(() =>
      expect(enqueueMock).toHaveBeenCalledWith({
        mode: "auto",
        targets: [{ kind: "item", id: "movie-1" }],
      }),
    );
    expect(await screen.findByText(/Enrichment started/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: strings.admin.healthReal.queue.open })).toHaveAttribute(
      "href",
      "/admin/queue",
    );
  });

  it("opens the apply journey from a single row", async () => {
    renderAdminHealth();
    await screen.findByText("Example Title");

    fireEvent.click(screen.getAllByRole("button", { name: strings.admin.healthReal.fixMetadata })[0]);

    expect(await screen.findByText(strings.admin.healthReal.journey.title)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.journey.step(1, 1))).toBeInTheDocument();
    expect(await screen.findByLabelText(strings.admin.healthReal.provider)).toBeInTheDocument();
  });

  it("selects and clears the current page from the header checkbox", async () => {
    renderAdminHealth();
    await screen.findByText("Example Title");

    const selectPage = screen.getByRole("checkbox", {
      name: strings.admin.healthReal.table.selectPage,
    });
    fireEvent.click(selectPage);
    expect(await screen.findByText(strings.admin.healthReal.bulk.selected(3))).toBeInTheDocument();

    fireEvent.click(selectPage);
    await waitFor(() =>
      expect(screen.queryByText(strings.admin.healthReal.bulk.selected(3))).not.toBeInTheDocument(),
    );
  });

  it("keeps the selection when moving between pages", async () => {
    pendingGetMock.mockImplementation((query: { page?: number }) => {
      if (query.page === 2) {
        return Promise.resolve(apiOk({ ...PENDING_PAGE, page: 2, total: 30, rows: [FALLBACK_ROW] }));
      }
      return Promise.resolve(apiOk({ ...PENDING_PAGE, total: 30, rows: [MOVIE_ROW] }));
    });
    renderAdminHealth();
    await screen.findByText("Example Title");

    fireEvent.click(screen.getByRole("checkbox", { name: "Example Title" }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.nextPage }));
    expect(await screen.findByText("Fallback Title")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("checkbox", { name: "Fallback Title" }));
    expect(await screen.findByText(strings.admin.healthReal.bulk.selected(2))).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.prevPage }));
    expect(await screen.findByRole("checkbox", { name: "Example Title" })).toBeChecked();
  });

  it("renders the pending error state", async () => {
    pendingGetMock.mockRejectedValue(new Error("boom"));
    renderAdminHealth();

    expect(await screen.findByText(strings.error.generic)).toBeInTheDocument();
  });

  it("refreshes from the header status control", async () => {
    renderAdminHealth();
    await screen.findByText("Example Title");
    const initial = healthGetMock.mock.calls.length;

    fireEvent.click(screen.getByRole("button", { name: /Refresh/ }));

    await waitFor(() => expect(healthGetMock.mock.calls.length).toBeGreaterThan(initial));
  });

  it("pages the pending table", async () => {
    pendingGetMock.mockImplementation((query: { page?: number }) => {
      if (query.page === 2) {
        return Promise.resolve(apiOk({ ...PENDING_PAGE, page: 2, total: 30, rows: [FALLBACK_ROW] }));
      }
      return Promise.resolve(apiOk({ ...PENDING_PAGE, total: 30 }));
    });
    renderAdminHealth();
    await screen.findByText("Example Title");

    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.nextPage }));

    await waitFor(() =>
      expect(pendingGetMock).toHaveBeenLastCalledWith(expect.objectContaining({ page: 2 })),
    );
    expect(await screen.findByText("Fallback Title")).toBeInTheDocument();
  });

  it("shows a filter-aware empty state", async () => {
    pendingGetMock.mockImplementation((query: { bucket?: string }) =>
      Promise.resolve(
        apiOk(
          query.bucket === "fallback"
            ? { ...PENDING_PAGE, total: 0, rows: [] }
            : PENDING_PAGE,
        ),
      ),
    );
    renderAdminHealth();
    await screen.findByText("Example Title");

    fireEvent.click(screen.getByRole("button", { name: strings.browse.filtersTitle }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.bucketFallback }));

    expect(await screen.findByText(strings.admin.healthReal.emptyFiltered)).toBeInTheDocument();
  });

  it("shows the empty state when nothing is pending", async () => {
    pendingGetMock.mockResolvedValue(apiOk({ ...PENDING_PAGE, total: 0, rows: [] }));
    renderAdminHealth();

    expect(await screen.findByText(strings.admin.healthReal.empty)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.admin.healthReal.nextPage })).not.toBeInTheDocument();
  });

  it("renders collisions and episode gaps and queues a show rematch", async () => {
    healthGetMock.mockResolvedValue(
      apiOk({
        ...REPORT,
        collisions: {
          count: 51,
          truncated: true,
          items: [
            {
              library_id: "lib-2",
              winner_item_id: "winner-1",
              winner_path: "/tv/Show/S01E01.1080p.mkv",
              loser_path: "/tv/Show/S01E01.mkv",
              show_title: "Show",
              season_number: 1,
              episode_number: 1,
            },
          ],
        },
        episode_gaps: {
          count: 1,
          truncated: false,
          shows: [
            {
              id: "show-1",
              title: "Gap Show",
              local_unmatched: 2,
              provider_only: 1,
              special_gaps: 0,
              local_paths: ["/tv/Gap Show/S01E01.mkv"],
              provider_slots: ["1x3"],
              local_paths_truncated: true,
              provider_slots_truncated: false,
            },
          ],
        },
      }),
    );
    renderAdminHealth();

    expect(await screen.findByRole("heading", { name: strings.admin.healthReal.collisions })).toBeInTheDocument();
    expect(screen.getByText("S01E01.1080p.mkv")).toBeInTheDocument();
    expect(screen.getByText("S01E01.mkv")).toBeInTheDocument();
    expect(screen.getByTitle("/tv/Show/S01E01.1080p.mkv")).toBeInTheDocument();
    expect(screen.getByTitle("/tv/Show/S01E01.mkv")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.collisionsTruncated(1, 51))).toBeInTheDocument();
    expect(await screen.findByText("Gap Show")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.gapLocal(2))).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.gapProvider(1))).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.gapListTruncated)).toBeInTheDocument();

    fireEvent.click(
      screen.getByRole("button", { name: `${strings.admin.healthReal.gapRematch}: Gap Show` }),
    );
    await waitFor(() => expect(showEnrichMock).toHaveBeenCalledWith("show-1"));
    expect(await screen.findByText(strings.admin.healthReal.gapRematchStarted)).toBeInTheDocument();
  });
});
