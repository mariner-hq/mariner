import { beforeEach, describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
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

const REPORT: HealthReportResponse = {
  summary: "attention",
  checked_at: 1_700_000_000,
  missing: {
    count: 1,
    items: [{ id: "item-1", path: "/media/movies/Gone.mkv", title: "Gone", reason: "missing" }],
  },
  needs_review: { count: 0, items: [] },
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
});

describe("AdminHealthPage", () => {
  it("renders the health summary, buckets, pipeline status, and run action", async () => {
    healthGetMock.mockResolvedValue(apiOk(REPORT));
    renderAdminHealth();

    expect(await screen.findByRole("heading", { name: strings.admin.healthReal.title })).toBeInTheDocument();
    expect(await screen.findByText(strings.admin.healthReal.attention)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.missing })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.healthReal.needsReview })).toBeInTheDocument();
    expect(screen.getByText("Gone")).toBeInTheDocument();
    expect(screen.getByText("Movies")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.runCheck })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.healthReal.remove })).toBeInTheDocument();
  });

  it("shows the all-good summary and empty buckets when there are no issues", async () => {
    healthGetMock.mockResolvedValue(apiOk({ ...REPORT, summary: "ok", missing: { count: 0, items: [] } }));
    renderAdminHealth();

    expect(await screen.findByText(strings.admin.healthReal.ok)).toBeInTheDocument();
    expect(screen.getAllByText(strings.admin.healthReal.empty).length).toBe(2);
  });
});
