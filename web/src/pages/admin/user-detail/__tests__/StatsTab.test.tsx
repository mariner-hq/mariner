import { describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

const statsRef = vi.hoisted(() => ({
  current: {} as {
    data?: unknown;
    isPending: boolean;
    isError: boolean;
    refetch: () => void;
  },
}));

vi.mock("@/hooks/use-user-stats", () => ({
  useUserStats: () => statsRef.current,
}));

import { StatsTab } from "../StatsTab";

function renderTab() {
  const rootRoute = createRootRoute({ component: Outlet });
  const itemRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/item/$id",
    component: () => <div />,
  });
  const tabRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/stats",
    component: () => <StatsTab userId="u-1" />,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([itemRoute, tabRoute]),
    history: createMemoryHistory({ initialEntries: ["/stats"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

const STATS = {
  total_watched_seconds: 36_000,
  total_completed_items: 12,
  total_plays: 20,
  in_progress_items: 3,
  monthly: [
    { month: "2026-07", watched_seconds: 20_000 },
    { month: "2026-06", watched_seconds: 16_000 },
  ],
  library_breakdown: [
    { library_id: "lib-1", library_name: "Movies", watched_seconds: 20_000, completed_items: 5, plays: 8 },
  ],
  top_titles: [
    {
      media_item_id: "item-1",
      title: "Example Title",
      poster_url: null,
      watched_seconds: 20_000,
      plays: 8,
    },
  ],
};

describe("StatsTab", () => {
  it("renders totals, the per-library breakdown and the top titles", async () => {
    statsRef.current = { data: STATS, isPending: false, isError: false, refetch: vi.fn() };

    renderTab();

    expect(await screen.findByText(strings.admin.users.statsTotalWatched)).toBeInTheDocument();
    // Total watches counts rewatches (plays), not distinct titles.
    expect(await screen.findByText("20")).toBeInTheDocument();
    expect(await screen.findByText("80%")).toBeInTheDocument(); // older server
    expect(await screen.findByText("Movies")).toBeInTheDocument();
    expect((await screen.findAllByText("Example Title")).length).toBeGreaterThan(0);
  });

  it.each([
    ["an unfinished rewatch", 1, "100%"],
    ["a new unfinished title", 2, "50%"],
  ] as const)("counts distinct titles for %s", async (_, started, rate) => {
    statsRef.current = {
      data: { ...STATS, total_completed_items: 1, in_progress_items: 1, total_started_items: started },
      isPending: false,
      isError: false,
      refetch: vi.fn(),
    };
    renderTab();
    expect(await screen.findByText(rate)).toBeInTheDocument();
    expect(screen.getByText("1")).toBeInTheDocument();
  });

  it("renders the empty state when there is no watch history", async () => {
    statsRef.current = {
      data: {
        total_watched_seconds: 0,
        total_completed_items: 0,
        total_plays: 0,
        in_progress_items: 0,
        monthly: [],
        library_breakdown: [],
        top_titles: [],
      },
      isPending: false,
      isError: false,
      refetch: vi.fn(),
    };

    renderTab();

    expect(await screen.findByText(strings.admin.users.statsEmpty)).toBeInTheDocument();
  });

  it("renders the error state on a failed fetch", async () => {
    statsRef.current = {
      data: undefined,
      isPending: false,
      isError: true,
      refetch: vi.fn(),
    };

    renderTab();

    expect(await screen.findByText(strings.error.generic)).toBeInTheDocument();
  });
});
