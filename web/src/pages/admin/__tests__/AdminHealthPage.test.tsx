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
type NeedsReviewPageResponse = components["schemas"]["NeedsReviewPageResponse"];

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
const needsReviewMock = mocks("admin.needs_review.get");
const providersMock = mocks("admin.metadata.providers.get");

const REPORT: HealthReportResponse = {
  summary: "attention",
  checked_at: 1_700_000_000,
  missing: {
    count: 1,
    items: [{ id: "item-1", path: "/media/movies/Gone.mkv", title: "Gone", reason: "missing" }],
  },
  needs_review: { items: { count: 0, items: [] }, shows: { count: 0, items: [] } },
  fallback: { items: { count: 0, items: [] }, shows: { count: 0, items: [] } },
  missing_metadata: { items: { count: 0, items: [] }, shows: { count: 0, items: [] } },
  libraries: [
    {
      library_id: "lib-1",
      name: "Movies",
      scan_status: "idle",
      enrichment_status: "idle",
      enrichment_done: 10,
      enrichment_total: 10,
      enrichment_failed: 0,
      probe_status: "idle",
      probe_done: 5,
      probe_total: 5,
      probe_failed: 0,
    },
  ],
};

/** Default needs-review pages: one movie row + one TV show row (with extras). */
const MOVIE_PAGE: NeedsReviewPageResponse = {
  type: "movie",
  total: 2,
  page: 1,
  limit: 25,
  items: [
    {
      id: "nr-item-1",
      title: "Odd (2010)",
      path: "/media/movies/Example Title (2010).mkv",
      media_type: "movie",
      reason: null,
      bucket: "needs_review",
    },
    {
      id: "fb-1",
      title: "Stuck (2010)",
      path: "/media/movies/Stuck File.mkv",
      media_type: "movie",
      reason: null,
      bucket: "fallback",
    },
  ],
  shows: [],
  orphan_extras: 0,
};

const TV_PAGE: NeedsReviewPageResponse = {
  type: "tv",
  total: 1,
  page: 1,
  limit: 25,
  items: [],
  shows: [
    {
      id: "show-1",
      title: "Example Title",
      reason: "missing poster · 5 episodes without metadata",
      unassigned_extras: 245,
    },
  ],
  orphan_extras: 3,
};

function renderAdminHealth() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const healthRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/health", component: AdminHealthPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([healthRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/health"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  healthGetMock.mockReset();
  needsReviewMock.mockReset();
  providersMock.mockReset();
  // Both columns resolve to their default pages unless a test overrides.
  needsReviewMock.mockImplementation((query) => {
    if (query.type === "movie") return Promise.resolve(apiOk(MOVIE_PAGE));
    return Promise.resolve(apiOk(TV_PAGE));
  });
});

describe("AdminHealthPage", () => {
  it("renders the summary, ONE needs-review section with Movies/TV Shows columns, and missing files", async () => {
    healthGetMock.mockResolvedValue(apiOk(REPORT));
    renderAdminHealth();

    expect(await screen.findByRole("heading", { name: strings.admin.healthReal.title })).toBeInTheDocument();
    expect(await screen.findByText(strings.admin.healthReal.attention)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.needsReview })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.moviesColumn })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.tvShowsColumn })).toBeInTheDocument();

    // Movie rows lead with the full file path; the matched title is secondary.
    expect(await screen.findByText("/media/movies/Example Title (2010).mkv")).toBeInTheDocument();
    expect(screen.getByText("Odd (2010)")).toBeInTheDocument();
    // Bucket badges distinguish needs-review from fallback rows.
    expect(screen.getByText(strings.admin.healthReal.bucketNeedsReview)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.bucketFallback)).toBeInTheDocument();

    // TV rows roll up: one show row with its reason + the extras badge.
    expect(await screen.findByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText("missing poster · 5 episodes without metadata")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.extrasBadge(245))).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.orphanExtras(3))).toBeInTheDocument();

    // Missing-files flat bucket with a per-file action.
    expect(screen.getByText("Gone")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.remove })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.runCheck })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: strings.admin.healthReal.pipeline })).not.toBeInTheDocument();
  });

  it("pages the movies column when a page contains more rows than the limit", async () => {
    healthGetMock.mockResolvedValue(apiOk(REPORT));
    needsReviewMock.mockImplementation((query) => {
      if (query.type === "movie") {
        if (query.page === 1) {
          return Promise.resolve(
            apiOk({
              ...MOVIE_PAGE,
              items: MOVIE_PAGE.items.slice(0, 1),
              total: 30,
            }),
          );
        }
        return Promise.resolve(
          apiOk({
            ...MOVIE_PAGE,
            page: 2,
            items: [{ ...MOVIE_PAGE.items[1] }],
            total: 30,
          }),
        );
      }
      return Promise.resolve(apiOk(TV_PAGE));
    });
    renderAdminHealth();

    // Page 1: first movie row, "Page 1 of 2" label, Next enabled.
    expect(await screen.findByText("/media/movies/Example Title (2010).mkv")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.pageLabel(1, 2))).toBeInTheDocument();
    const next = screen.getByRole("button", { name: strings.admin.healthReal.nextPage });
    expect(next).not.toBeDisabled();

    // Advance to page 2: second movie row appears, Previous enabled, Next disabled.
    fireEvent.click(next);
    expect(await screen.findByText("/media/movies/Stuck File.mkv")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.pageLabel(2, 2))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.prevPage })).not.toBeDisabled();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.nextPage })).toBeDisabled();
  });

  it("opens the manual-resolve dialog for a movie row and a show row", async () => {
    healthGetMock.mockResolvedValue(apiOk(REPORT));
    providersMock.mockResolvedValue(
      apiOk({ names: ["TMDb", "TVDB"], defaults: { movie: "TMDb", tv: "TVDB" } }),
    );
    renderAdminHealth();

    // Movie row → item-kind dialog.
    const fixButtons = await screen.findAllByRole("button", { name: strings.admin.healthReal.fixMetadata });
    expect(fixButtons.length).toBeGreaterThanOrEqual(2);
    fireEvent.click(fixButtons[0]);
    await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });
    expect(screen.getByLabelText(strings.admin.healthReal.query)).toBeInTheDocument();
    fireEvent.click(screen.getAllByRole("button", { name: strings.common.closeDialog })[1]);

    // Show row → show-kind dialog.
    fireEvent.click(fixButtons[fixButtons.length - 1]);
    await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });
    expect(screen.getByLabelText(strings.admin.healthReal.query)).toBeInTheDocument();
  });

  it("shows the all-good summary and empty buckets when there are no issues", async () => {
    healthGetMock.mockResolvedValue(apiOk({ ...REPORT, summary: "ok", missing: { count: 0, items: [] } }));
    needsReviewMock.mockImplementation((query) =>
      Promise.resolve(
        apiOk({
          type: query.type,
          total: 0,
          page: 1,
          limit: 25,
          items: [],
          shows: [],
          orphan_extras: 0,
        }),
      ),
    );
    renderAdminHealth();

    expect(await screen.findByText(strings.admin.healthReal.ok)).toBeInTheDocument();
    // Both columns settle (their count badges move from "…" to "0") before
    // counting empty states — the columns resolve a beat after the summary.
    await waitFor(() => expect(screen.getAllByText("0").length).toBeGreaterThanOrEqual(2));
    // Both columns + the missing bucket show the empty state.
    expect(screen.getAllByText(strings.admin.healthReal.empty)).toHaveLength(3);
    // No pagination controls when a column has a single page.
    expect(screen.queryByRole("button", { name: strings.admin.healthReal.nextPage })).not.toBeInTheDocument();
  });
});
