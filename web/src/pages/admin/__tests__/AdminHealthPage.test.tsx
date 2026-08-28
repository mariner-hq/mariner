import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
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
const providersMock = mocks("admin.metadata.providers.get");

const REPORT: HealthReportResponse = {
  summary: "attention",
  checked_at: 1_700_000_000,
  missing: {
    count: 1,
    items: [{ id: "item-1", path: "/media/movies/Gone.mkv", title: "Gone", reason: "missing" }],
  },
  needs_review: {
    items: {
      count: 1,
      items: [
        {
          id: "nr-item-1",
          title: "Odd (2010)",
          path: "/media/movies/Example Title (2010).mkv",
          media_type: "movie",
        },
      ],
    },
    shows: { count: 0, items: [] },
  },
  fallback: {
    items: {
      count: 1,
      items: [
        { id: "fb-1", title: "Stuck (2010)", path: "/media/movies/Stuck File.mkv", media_type: "movie" },
      ],
    },
    shows: { count: 0, items: [] },
  },
  missing_metadata: {
    items: { count: 0, items: [] },
    shows: { count: 1, items: [{ id: "show-1", title: "New Show", path: null, media_type: "tv" }] },
  },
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
  providersMock.mockReset();
});

describe("AdminHealthPage", () => {
  it("renders the health summary, sections, and merged unresolved-metadata subgroups", async () => {
    healthGetMock.mockResolvedValue(apiOk(REPORT));
    renderAdminHealth();

    expect(await screen.findByRole("heading", { name: strings.admin.healthReal.title })).toBeInTheDocument();
    expect(await screen.findByText(strings.admin.healthReal.attention)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.missing })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.needsReview })).toBeInTheDocument();
    // Needs-review rows lead with the full file path (the matched title is
    // secondary — it can be wrong), and shows keep their title.
    expect(screen.getByText("/media/movies/Example Title (2010).mkv")).toBeInTheDocument();
    expect(screen.getByText("Odd (2010)")).toBeInTheDocument();
    // The two old sections are merged into one "Unresolved metadata" section.
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.unresolvedMetadata })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Awaiting metadata match" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Missing metadata" })).not.toBeInTheDocument();

    // The "TV shows" subgroup label appears once per split section (needs_review
    // + unresolved metadata) — exactly two.
    expect(screen.getAllByText(strings.admin.healthReal.metadataShows).length).toBe(2);
    expect(screen.getAllByText(strings.admin.healthReal.metadataItems).length).toBe(2);

    // Fallback + missing-metadata rows consolidate into the merged section.
    expect(screen.getByText("/media/movies/Stuck File.mkv")).toBeInTheDocument();
    expect(screen.getByText("Stuck (2010)")).toBeInTheDocument();
    expect(screen.getByText("New Show")).toBeInTheDocument();

    // Missing-files flat bucket with a per-file action.
    expect(screen.getByText("Gone")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.remove })).toBeInTheDocument();

    // No Enrich action anywhere — every show resolves via "Fix metadata".
    expect(screen.queryByRole("button", { name: "Enrich" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.runCheck })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: strings.admin.healthReal.pipeline })).not.toBeInTheDocument();
  });

  it("uses a 2-column layout for the split sections", async () => {
    healthGetMock.mockResolvedValue(apiOk(REPORT));
    const { container } = renderAdminHealth();
    await screen.findByRole("heading", { name: strings.admin.healthReal.needsReview });

    const grids = container.querySelectorAll("div.lg\\:grid-cols-2");
    expect(grids.length).toBe(2);
  });

  it("opens the manual-resolve dialog for a show row in the merged section", async () => {
    healthGetMock.mockResolvedValue(apiOk(REPORT));
    providersMock.mockResolvedValue(
      apiOk({ names: ["TMDb", "TVDB"], defaults: { movie: "TMDb", tv: "TVDB" } }),
    );
    renderAdminHealth();

    // The only show row ("New Show") is in the merged unresolved section; its
    // "Fix metadata" action opens the resolve dialog populated for a show.
    const fixButtons = await screen.findAllByRole("button", { name: strings.admin.healthReal.fixMetadata });
    expect(fixButtons.length).toBeGreaterThanOrEqual(2);
    fireEvent.click(fixButtons[fixButtons.length - 1]);

    await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });
    // The dialog's search surface is present for the show row.
    expect(screen.getByLabelText(strings.admin.healthReal.query)).toBeInTheDocument();
  });

  it("shows the all-good summary and empty buckets when there are no issues", async () => {
    healthGetMock.mockResolvedValue(
      apiOk({
        ...REPORT,
        summary: "ok",
        missing: { count: 0, items: [] },
        needs_review: {
          items: { count: 0, items: [] },
          shows: { count: 0, items: [] },
        },
        fallback: {
          items: { count: 0, items: [] },
          shows: { count: 0, items: [] },
        },
        missing_metadata: {
          items: { count: 0, items: [] },
          shows: { count: 0, items: [] },
        },
      }),
    );
    renderAdminHealth();

    expect(await screen.findByText(strings.admin.healthReal.ok)).toBeInTheDocument();
    // needs_review (items+shows), unresolved merged section (items+shows), missing.
    expect(screen.getAllByText(strings.admin.healthReal.empty).length).toBe(5);
  });
});
