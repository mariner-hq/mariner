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
const showsEnrichMock = mocks("shows.enrich.post");

const REPORT: HealthReportResponse = {
  summary: "attention",
  checked_at: 1_700_000_000,
  missing: {
    count: 1,
    items: [{ id: "item-1", path: "/media/movies/Gone.mkv", title: "Gone", reason: "missing" }],
  },
  needs_review: {
    items: { count: 0, items: [] },
    shows: { count: 0, items: [] },
  },
  fallback: {
    items: {
      count: 1,
      items: [{ id: "fb-1", title: "Stuck (2010)" }],
    },
    shows: { count: 0, items: [] },
  },
  missing_metadata: {
    items: { count: 0, items: [] },
    shows: { count: 1, items: [{ id: "show-1", title: "New Show" }] },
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

/** Every show "Enrich"/"Enriching…" button currently mounted. */
function getEnrichButtons(): HTMLElement[] {
  const labels = new Set<string>([
    strings.admin.healthReal.enrichShow,
    strings.admin.healthReal.enrichingShow,
  ]);
  return screen.getAllByRole("button").filter((b) =>
    labels.has((b.textContent ?? "").trim()),
  );
}

beforeEach(() => {
  healthGetMock.mockReset();
  showsEnrichMock.mockReset();
});

describe("AdminHealthPage", () => {
  it("renders the health summary, buckets, missing-metadata subgroups, and run action", async () => {
    healthGetMock.mockResolvedValue(apiOk(REPORT));
    renderAdminHealth();

    expect(await screen.findByRole("heading", { name: strings.admin.healthReal.title })).toBeInTheDocument();
    expect(await screen.findByText(strings.admin.healthReal.attention)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.missing })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.needsReview })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.fallback })).toBeInTheDocument();
    expect(screen.getByText("Stuck (2010)")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.missingMetadata })).toBeInTheDocument();
    // The "Shows" subgroup label appears once per split bucket (needs_review,
    // fallback, missing_metadata) — all three render it.
    expect(screen.getAllByText(strings.admin.healthReal.metadataShows).length).toBe(3);
    expect(screen.getByText("New Show")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.enrichShow })).toBeInTheDocument();
    expect(screen.getByText("Gone")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.runCheck })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.remove })).toBeInTheDocument();
    // The pipeline section is gone — the library page covers scan status.
    expect(screen.queryByRole("heading", { name: strings.admin.healthReal.pipeline })).not.toBeInTheDocument();
  });

  it("enriches a TV show via the shows.enrich endpoint when Enrich is clicked", async () => {
    healthGetMock.mockResolvedValue(apiOk(REPORT));
    showsEnrichMock.mockResolvedValue(apiOk({ status: 202 }));
    renderAdminHealth();

    const enrichButton = await screen.findByRole("button", { name: strings.admin.healthReal.enrichShow });
    fireEvent.click(enrichButton);

    await waitFor(() => expect(showsEnrichMock).toHaveBeenCalledWith("show-1"));
  });

  it("shows an Enriching… busy state on the enriched show while in flight", async () => {
    // Two missing shows so we can assert the second is blocked while the first
    // is mid-enrich (the mutation is single-flight — no overlapping fires).
    healthGetMock.mockResolvedValue(
      apiOk({
        ...REPORT,
        missing_metadata: {
          ...REPORT.missing_metadata,
          shows: {
            count: 2,
            items: [
              { id: "show-1", title: "New Show" },
              { id: "show-2", title: "Other Show" },
            ],
          },
        },
      }),
    );
    let resolve!: (v: unknown) => void;
    showsEnrichMock.mockImplementation(
      () => new Promise((res) => (resolve = res)),
    );
    renderAdminHealth();

    const enrichButtons = await screen.findAllByRole("button", { name: strings.admin.healthReal.enrichShow });
    expect(enrichButtons).toHaveLength(2);
    fireEvent.click(enrichButtons[0]);

    // While the mutation is in flight, the clicked row flips to a disabled
    // "Enriching…" button and the OTHER show's button is also disabled (no
    // overlapping fires).
    await waitFor(() => expect(showsEnrichMock).toHaveBeenCalledWith("show-1"));
    const busyButton = await screen.findByRole("button", { name: strings.admin.healthReal.enrichingShow });
    expect(busyButton).toBeDisabled();
    expect(getEnrichButtons().every((b) => b.hasAttribute("disabled"))).toBe(true);

    // Once the run lands (202), the busy state clears and buttons re-enable.
    resolve(apiOk({ status: 202 }));
    await waitFor(() =>
      expect(
        screen.queryByRole("button", { name: strings.admin.healthReal.enrichingShow }),
      ).not.toBeInTheDocument(),
    );
    expect(getEnrichButtons().every((b) => !b.hasAttribute("disabled"))).toBe(true);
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
    // needs_review (items+shows), fallback (items+shows), missing, missing_metadata (items+shows).
    expect(screen.getAllByText(strings.admin.healthReal.empty).length).toBe(7);
  });
});
