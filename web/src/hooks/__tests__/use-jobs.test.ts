import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, waitFor } from "@testing-library/react";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { FakeEventSource } from "@/test/mocks/event-source";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import {
  useCancelJob,
  useJobRuns,
  useJobSummary,
  useJobs,
  useRetryJob,
} from "@/hooks/use-jobs";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const listMock = mocks("jobs.admin.list.get");
const cancelMock = mocks("jobs.admin.cancel.post");
const retryMock = mocks("jobs.admin.retry.post");
const runsMock = mocks("jobs.admin.runs.get");
const summaryMock = mocks("jobs.admin.summary.get");

beforeEach(() => {
  vi.clearAllMocks();
});

describe("use-jobs hooks", () => {
  it("useJobs fetches the queue page with the active filter", async () => {
    listMock.mockResolvedValue(apiOk({ jobs: [], total: 0 }));

    const { result } = renderHookWithProvider(() => useJobs());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(listMock).toHaveBeenCalledWith({
      status: undefined,
      kind: undefined,
      limit: undefined,
      offset: undefined,
    });
  });

  it("cancel and retry drive the admin routes", async () => {
    cancelMock.mockResolvedValue(apiOk({}));
    retryMock.mockResolvedValue(apiOk({}));

    const cancel = renderHookWithProvider(() => useCancelJob());
    await cancel.result.current.mutateAsync("job-1");
    expect(cancelMock).toHaveBeenCalledWith("job-1");

    const retry = renderHookWithProvider(() => useRetryJob());
    await retry.result.current.mutateAsync("job-2");
    expect(retryMock).toHaveBeenCalledWith("job-2");
  });

  it("useJobSummary fetches the aggregate counts", async () => {
    summaryMock.mockResolvedValue(
      apiOk({
        queued: 2,
        waiting: 1,
        running: 1,
        succeeded: 4,
        failed: 0,
        cancelled: 0,
        total: 7,
        kinds: [{ kind: "download_transcode", label: "Download transcode" }],
      }),
    );

    const { result } = renderHookWithProvider(() => useJobSummary(true));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(summaryMock).toHaveBeenCalledWith({});
    expect(result.current.data?.queued).toBe(2);
  });

  it("useJobRuns stays idle until a job is selected", () => {
    const { result } = renderHookWithProvider(() => useJobRuns(null));
    expect(result.current.fetchStatus).toBe("idle");
    expect(runsMock).not.toHaveBeenCalled();
  });
});

describe("use-jobs live updates", () => {
  const summary = {
    queued: 2,
    waiting: 1,
    running: 1,
    succeeded: 4,
    failed: 0,
    cancelled: 0,
    total: 7,
    kinds: [],
  };

  beforeEach(() => {
    FakeEventSource.instances = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    listMock.mockResolvedValue(apiOk({ jobs: [], total: 0 }));
    summaryMock.mockResolvedValue(apiOk(summary));
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  function renderQueue() {
    return renderHookWithProvider(() => ({
      jobs: useJobs({ status: "running" }),
      summary: useJobSummary(true),
    }));
  }

  it("invalidates the current list filter and the summary on job.updated", async () => {
    renderQueue();
    await waitFor(() => expect(listMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(summaryMock).toHaveBeenCalledTimes(1));

    act(() => {
      FakeEventSource.instances[0].emit("job.updated", {
        job_id: "job-1",
        status: "running",
      });
    });

    await waitFor(() => expect(listMock).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(summaryMock).toHaveBeenCalledTimes(2));
  });

  it("refetches both snapshots after a reconnect", async () => {
    renderQueue();
    await waitFor(() => expect(listMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(summaryMock).toHaveBeenCalledTimes(1));

    act(() => {
      FakeEventSource.instances[0].reconnect();
    });

    await waitFor(() => expect(listMock).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(summaryMock).toHaveBeenCalledTimes(2));
  });
});
