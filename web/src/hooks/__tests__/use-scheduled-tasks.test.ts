import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { FakeEventSource } from "@/test/mocks/event-source";
import { apiOk } from "@/test/api";
import {
  useCreateScheduledTask,
  useDeleteScheduledTask,
  useJobKinds,
  useRunScheduledTask,
  useScheduledTasks,
  useTaskRuns,
  useUpdateScheduledTask,
} from "@/hooks/use-scheduled-tasks";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const listGet = mocks("scheduled_tasks.admin.list.get");
const listPost = mocks("scheduled_tasks.admin.list.post");
const patchMock = mocks("scheduled_tasks.admin.patch.patch");
const deleteMock = mocks("scheduled_tasks.admin.deleteById.delete");
const runMock = mocks("scheduled_tasks.admin.run.post");
const runsGet = mocks("scheduled_tasks.admin.runs.get");
const kindsGet = mocks("scheduled_tasks.admin.job_kinds.get");

const TASK = {
  id: "t-1",
  kind: "scan",
  subject: "lib-1",
  schedule: { kind: "interval", seconds: 3600 },
  enabled: true,
  next_run_at: 10,
  last_run_at: null,
  last_status: null,
  last_error: null,
  last_duration_ms: null,
  consecutive_failures: 0,
  created_at: 1,
  updated_at: 1,
};

beforeEach(() => {
  for (const mock of [listGet, listPost, patchMock, deleteMock, runMock, runsGet, kindsGet]) {
    mock.mockReset();
  }
  // `useScheduledTasks` subscribes to the SSE feed for live refresh; jsdom has
  // no EventSource.
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("use-scheduled-tasks", () => {
  it("lists tasks and kinds", async () => {
    listGet.mockResolvedValue(apiOk([TASK]));
    kindsGet.mockResolvedValue(
      apiOk([{ kind: "scan", label: "Library scan", requires_subject: true, default_spec: null }]),
    );

    const tasks = renderHookWithProvider(() => useScheduledTasks());
    await vi.waitFor(() => expect(tasks.result.current.isSuccess).toBe(true));
    expect(tasks.result.current.data).toEqual([TASK]);

    const kinds = renderHookWithProvider(() => useJobKinds());
    await vi.waitFor(() => expect(kinds.result.current.isSuccess).toBe(true));
    expect(kinds.result.current.data?.[0].kind).toBe("scan");
  });

  it("creates, updates, runs and deletes", async () => {
    listPost.mockResolvedValue(apiOk(TASK));
    patchMock.mockResolvedValue(apiOk(undefined));
    runMock.mockResolvedValue(apiOk(undefined));
    deleteMock.mockResolvedValue(apiOk(undefined));

    const create = renderHookWithProvider(() => useCreateScheduledTask());
    create.result.current.mutate({
      kind: "scan",
      subject: "lib-1",
      schedule: { kind: "interval", seconds: 3600 },
      enabled: true,
    });
    await vi.waitFor(() => expect(create.result.current.isSuccess).toBe(true));
    expect(listPost).toHaveBeenCalled();

    const update = renderHookWithProvider(() => useUpdateScheduledTask());
    update.result.current.mutate({
      id: "t-1",
      schedule: { kind: "daily", hour: 3, minute: 0 },
      enabled: false,
    });
    await vi.waitFor(() => expect(update.result.current.isSuccess).toBe(true));
    expect(patchMock).toHaveBeenCalledWith("t-1", {
      schedule: { kind: "daily", hour: 3, minute: 0 },
      enabled: false,
    });

    const run = renderHookWithProvider(() => useRunScheduledTask());
    run.result.current.mutate("t-1");
    await vi.waitFor(() => expect(run.result.current.isSuccess).toBe(true));
    expect(runMock).toHaveBeenCalledWith("t-1");

    const remove = renderHookWithProvider(() => useDeleteScheduledTask());
    remove.result.current.mutate("t-1");
    await vi.waitFor(() => expect(remove.result.current.isSuccess).toBe(true));
    expect(deleteMock).toHaveBeenCalledWith("t-1");
  });

  it("fetches runs only when a task id is present", async () => {
    runsGet.mockResolvedValue(apiOk([]));
    const { result } = renderHookWithProvider(() => useTaskRuns(null));
    expect(result.current.isPending).toBe(true);
    expect(runsGet).not.toHaveBeenCalled();

    const withId = renderHookWithProvider(() => useTaskRuns("t-1"));
    await vi.waitFor(() => expect(withId.result.current.isSuccess).toBe(true));
    expect(runsGet).toHaveBeenCalledWith("t-1");
  });
});
