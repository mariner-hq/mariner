import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, within } from "@testing-library/react";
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

vi.mock("@/hooks/use-libraries", () => ({
  useLibraries: () => ({ data: [{ id: "lib-1", name: "Movies" }], isPending: false }),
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

beforeEach(() => mutate.mockReset());

describe("AdminScheduledTasksPage", () => {
  it("lists tasks with a human schedule description and the library name as scope", async () => {
    renderPage();

    expect(await screen.findByRole("heading", { name: strings.admin.tasks.title })).toBeInTheDocument();
    // Kind label resolved from the registry, not the raw token.
    expect(screen.getByText("Library scan")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.tasks.intervalEvery(3600))).toBeInTheDocument();
    // The scan subject is rendered as the library's name, not its opaque id.
    expect(screen.getByText("Movies")).toBeInTheDocument();
  });

  it("offers no add action when every task already exists", async () => {
    renderPage();

    const add = await screen.findByRole("button", { name: strings.admin.tasks.create });
    expect(add).toBeDisabled();
    expect(screen.getByText(strings.admin.tasks.allScheduled)).toBeInTheDocument();
  });

  it("confirms before deleting a task (ADR-011/074)", async () => {
    renderPage();

    fireEvent.click(
      await screen.findByRole("button", { name: strings.admin.tasks.remove }),
    );

    const dialog = await screen.findByRole("dialog", {
      name: strings.admin.tasks.removeTitle,
    });
    expect(within(dialog).getByText(strings.admin.tasks.removeBody)).toBeInTheDocument();
    // Nothing is deleted until the confirmation is accepted.
    expect(mutate).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.tasks.remove }));
    expect(mutate).toHaveBeenCalledWith("t-1", expect.anything());
  });
});
