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
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

const cancelMock = vi.fn();
const retryMock = vi.fn();

const refs = vi.hoisted(() => ({
  data: { jobs: [] as unknown[], total: 0 },
  runs: [] as unknown[],
  summaryError: false,
}));

const RUNNING_JOB = {
  id: "j-1",
  kind: "download_transcode",
  label: "Download transcode",
  subject: "item-1",
  subject_title: "Example Title",
  status: "running",
  priority: 0,
  attempts: 1,
  max_attempts: 1,
  interruptions: 0,
  max_interruptions: 2,
  owner_user_id: "u-1",
  owner_username: "nour",
  progress: { done: 42, total: 100, unit: "us", percent: 42, rate: 1.2 },
  waiting_reason: null,
  error: null,
  created_at: 1_700_000_000,
  started_at: 1_700_000_010,
  finished_at: null,
};

const FAILED_JOB = {
  ...RUNNING_JOB,
  id: "j-2",
  status: "failed",
  owner_username: null,
  progress: null,
  finished_at: 1_700_000_100,
  error: "ffmpeg exited with status 1",
};

vi.mock("@/hooks/use-jobs", () => ({
  useJobs: () => ({
    data: refs.data,
    isLoading: false,
    isError: false,
    refetch: vi.fn(),
  }),
  useJobSummary: () => ({
    data: refs.summaryError
      ? undefined
      : {
          queued: 0,
          waiting: 0,
          running: 1,
          succeeded: 4,
          failed: 1,
          cancelled: 0,
          total: 6,
          kinds: [{ kind: "download_transcode", label: "Download transcode" }],
        },
    isLoading: false,
    isError: refs.summaryError,
    refetch: vi.fn(),
  }),
  useJobRuns: () => ({ data: refs.runs, isLoading: false }),
  useCancelJob: () => ({ mutate: cancelMock, isPending: false, isError: false }),
  useRetryJob: () => ({ mutate: retryMock, isPending: false, isError: false }),
}));

import { AdminQueuePage } from "../AdminQueuePage";

function renderPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({
    getParentRoute: () => rootRoute,
    id: "auth-guard",
    component: Outlet,
  });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const queueRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/queue",
    component: AdminQueuePage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      authGuardRoute.addChildren([shellRoute.addChildren([queueRoute])]),
    ]),
    history: createMemoryHistory({ initialEntries: ["/admin/queue"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  cancelMock.mockReset();
  retryMock.mockReset();
  refs.data = { jobs: [RUNNING_JOB], total: 1 };
  refs.runs = [];
  refs.summaryError = false;
});

describe("AdminQueuePage", () => {
  it("lists a running job with its owner, status and live percentage", async () => {
    renderPage();

    expect(
      await screen.findByRole("heading", { name: strings.admin.queue.title }),
    ).toBeInTheDocument();
    expect(screen.getAllByText("Download preparation").length).toBeGreaterThan(0);
    expect(screen.getByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText("nour")).toBeInTheDocument();
    expect(screen.getAllByText(strings.admin.queue.summaryCompleted).length).toBeGreaterThan(0);
    expect(screen.getAllByText(strings.admin.queue.summaryCompletedHint).length).toBeGreaterThan(0);
    // The status filter also lists the label; the table row is the one that matters.
    expect(screen.getAllByText("Running").length).toBeGreaterThan(0);
    expect(screen.getByText("42%")).toBeInTheDocument();
  });

  it("cancels a running job and retries a failed one", async () => {
    refs.data = { jobs: [RUNNING_JOB, FAILED_JOB], total: 2 };
    renderPage();

    const cancel = await screen.findByRole("button", {
      name: strings.admin.queue.cancelJob,
    });
    fireEvent.click(cancel);
    expect(cancelMock).toHaveBeenCalledWith("j-1");

    const retry = screen.getByRole("button", { name: strings.admin.queue.retryJob });
    fireEvent.click(retry);
    expect(retryMock).toHaveBeenCalledWith("j-2");

    // A job without an owner is attributed to the server, not a blank cell.
    expect(screen.getByText(strings.admin.queue.system)).toBeInTheDocument();
  });

  it("shows the attempt history drawer with the recorded outcome", async () => {
    refs.runs = [
      {
        id: "r-1",
        attempt: 1,
        started_at: 1_700_000_010,
        finished_at: 1_700_000_020,
        status: "succeeded",
        error: null,
        summary: "done",
      },
    ];
    renderPage();

    fireEvent.click(
      await screen.findByRole("button", { name: strings.admin.queue.history }),
    );

    expect(await screen.findByText(strings.admin.queue.historyTitle)).toBeInTheDocument();
    expect(screen.getByRole("dialog")).toHaveTextContent(strings.jobKinds.download_transcode);
    expect(await screen.findByText(/done/)).toBeInTheDocument();
  });

  it("shows a retryable error when the queue totals fail", async () => {
    refs.summaryError = true;
    renderPage();

    expect(await screen.findByText(strings.admin.queue.summaryError)).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: strings.admin.queue.tryAgain }),
    ).toBeInTheDocument();
  });

  it("renders the empty state when nothing is queued", async () => {
    refs.data = { jobs: [], total: 0 };
    renderPage();

    expect(await screen.findByText(strings.admin.queue.empty)).toBeInTheDocument();
  });
});
