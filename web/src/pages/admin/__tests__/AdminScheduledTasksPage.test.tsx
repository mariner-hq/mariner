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

const refs = vi.hoisted(() => ({
  tasks: [] as unknown[],
  kinds: [] as unknown[],
}));

const SCAN_TASK = {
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
};
const SCAN_KIND = { kind: "scan", label: "Library scan", requires_subject: true, default_spec: null };

vi.mock("@/hooks/use-scheduled-tasks", () => ({
  useScheduledTasks: () => ({ data: refs.tasks, isPending: false, isError: false, refetch: vi.fn() }),
  useJobKinds: () => ({ data: refs.kinds }),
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

beforeEach(() => {
  mutate.mockReset();
  refs.tasks = [SCAN_TASK];
  refs.kinds = [SCAN_KIND];
});

describe("AdminScheduledTasksPage", () => {
  it("lists tasks with a human schedule description and the library name as scope", async () => {
    renderPage();

    expect(await screen.findByRole("heading", { name: strings.admin.tasks.title })).toBeInTheDocument();
    expect(screen.getByText("Library scan")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.tasks.intervalEvery(3600))).toBeInTheDocument();
    expect(screen.getByText("Movies")).toBeInTheDocument();
  });

  it("offers no add action when every task already exists", async () => {
    renderPage();

    const add = await screen.findByRole("button", { name: strings.admin.tasks.create });
    expect(add).toBeDisabled();
    expect(screen.getByText(strings.admin.tasks.allScheduled)).toBeInTheDocument();
  });

  it("guides a daily schedule with a labelled time picker, not bare number boxes", async () => {
    refs.tasks = [];
    refs.kinds = [
      {
        kind: "image_maintenance",
        label: "Artwork cache maintenance",
        requires_subject: false,
        default_spec: { kind: "daily", hour: 4, minute: 0 },
      },
    ];
    renderPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.tasks.create }));
    const dialog = await screen.findByRole("dialog", { name: strings.admin.tasks.createTitle });

    const repeats = within(dialog).getByLabelText(strings.admin.tasks.repeats);
    expect(repeats).toHaveValue("daily");

    expect(dialog.querySelector('input[type="time"]')).toBeInTheDocument();
    expect(within(dialog).getByLabelText(strings.admin.tasks.atTime)).toBeInTheDocument();
    expect(within(dialog).getByText(strings.admin.tasks.timezoneNote)).toBeInTheDocument();

    fireEvent.change(repeats, { target: { value: "interval" } });
    expect(within(dialog).getByLabelText(strings.admin.tasks.every)).toBeInTheDocument();
    expect(within(dialog).getByLabelText(strings.admin.tasks.unit)).toBeInTheDocument();
  });

  it("confirms before deleting a task (ADR-074)", async () => {
    renderPage();

    fireEvent.click(
      await screen.findByRole("button", { name: strings.admin.tasks.remove }),
    );

    const dialog = await screen.findByRole("dialog", {
      name: strings.admin.tasks.removeTitle,
    });
    expect(within(dialog).getByText(strings.admin.tasks.removeBody)).toBeInTheDocument();
    expect(mutate).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.tasks.remove }));
    expect(mutate).toHaveBeenCalledWith("t-1", expect.anything());
  });
});
