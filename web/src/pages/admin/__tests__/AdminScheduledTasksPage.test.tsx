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

const mutate = vi.fn();

vi.mock("@/hooks/use-scheduled-tasks", () => ({
  useScheduledTasks: () => ({
    data: [
      {
        id: "t-1",
        kind: "scan",
        subject: "lib-1",
        schedule: { kind: "interval", seconds: 3600 },
        enabled: true,
        next_run_at: 1_800_000_000,
        last_run_at: 1_700_000_000,
        last_status: "succeeded",
        last_error: null,
        last_duration_ms: 12,
        consecutive_failures: 0,
        created_at: 1_600_000_000,
        updated_at: 1_700_000_000,
      },
    ],
    isPending: false,
    isError: false,
    refetch: vi.fn(),
  }),
  useJobKinds: () => ({
    data: [{ kind: "scan", label: "Library scan", requires_subject: true, default_spec: null }],
  }),
  useCreateScheduledTask: () => ({ mutate, isPending: false, error: null }),
  useUpdateScheduledTask: () => ({ mutate, isPending: false, error: null }),
  useRunScheduledTask: () => ({ mutate, isPending: false, error: null }),
  useDeleteScheduledTask: () => ({ mutate, error: null }),
  useTaskRuns: () => ({ data: [], isPending: false }),
}));

import { AdminScheduledTasksPage } from "../AdminScheduledTasksPage";

function renderPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const tasksRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/tasks",
    component: AdminScheduledTasksPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      authGuardRoute.addChildren([shellRoute.addChildren([tasksRoute])]),
    ]),
    history: createMemoryHistory({ initialEntries: ["/admin/tasks"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminScheduledTasksPage", () => {
  it("lists tasks with a human schedule description", async () => {
    renderPage();

    expect(await screen.findByRole("heading", { name: strings.admin.tasks.title })).toBeInTheDocument();
    // Kind label resolved from the registry, not the raw token.
    expect(screen.getByText("Library scan")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.tasks.intervalEvery(3600))).toBeInTheDocument();
    expect(screen.getByText("lib-1")).toBeInTheDocument();
  });
});
