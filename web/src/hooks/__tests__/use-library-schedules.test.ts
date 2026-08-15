import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import {
  useDeleteSchedule,
  useLibrarySchedules,
  useUpsertSchedule,
} from "@/hooks/use-library-schedules";
import { apiOk } from "@/test/api";
import type { components } from "@/types/api";

type ScanScheduleResponse = components["schemas"]["ScanScheduleResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const schedulesMock = mocks("libraries.scan_schedules.get");
const schedulePutMock = mocks("libraries.schedule.put");
const scheduleDeleteMock = mocks("libraries.schedule.delete");

const SCHEDULE: ScanScheduleResponse = {
  id: "sched-1",
  library_id: "lib-1",
  enabled: true,
  interval_minutes: 60,
  created_at: 1_700_000_000,
  updated_at: 1_700_000_000,
  last_run_at: null,
  next_run_at: 1_700_003_600,
};

beforeEach(() => {
  schedulesMock.mockReset();
  schedulePutMock.mockReset();
  scheduleDeleteMock.mockReset();
});

describe("use-library-schedules hooks", () => {
  it("useLibrarySchedules returns every scan schedule from the API", async () => {
    schedulesMock.mockResolvedValue(apiOk([SCHEDULE]));

    const { result } = renderHookWithProvider(() => useLibrarySchedules());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual([SCHEDULE]);
  });

  it("useLibrarySchedules surfaces an API error with no data", async () => {
    schedulesMock.mockRejectedValue({ code: "forbidden", message: "Admin only" });

    const { result } = renderHookWithProvider(() => useLibrarySchedules());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));

    expect(result.current.data).toBeUndefined();
  });

  it("useUpsertSchedule puts the library id and body, then refetches the schedules", async () => {
    schedulesMock.mockResolvedValue(apiOk([SCHEDULE]));
    schedulePutMock.mockResolvedValue(apiOk({ ...SCHEDULE, interval_minutes: 1440 }));

    const { result } = renderHookWithProvider(() => ({
      schedules: useLibrarySchedules(),
      upsert: useUpsertSchedule(),
    }));
    await vi.waitFor(() => expect(result.current.schedules.isSuccess).toBe(true));
    const calls = schedulesMock.mock.calls.length;

    const saved = await result.current.upsert.mutateAsync({
      libraryId: "lib-1",
      body: { interval_minutes: 1440, enabled: true },
    });

    expect(schedulePutMock).toHaveBeenCalledWith("lib-1", { interval_minutes: 1440, enabled: true });
    expect(saved.interval_minutes).toBe(1440);
    await vi.waitFor(() => expect(schedulesMock.mock.calls.length).toBeGreaterThan(calls));
  });

  it("useDeleteSchedule surfaces a failed delete as an error", async () => {
    scheduleDeleteMock.mockResolvedValue({
      data: undefined,
      error: { code: "forbidden", message: "admin only" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => useDeleteSchedule());
    await expect(result.current.mutateAsync("lib-1")).rejects.toMatchObject({ code: "forbidden" });

    expect(scheduleDeleteMock).toHaveBeenCalledWith("lib-1");
  });

  it("useDeleteSchedule deletes by library id, then refetches the schedules", async () => {
    schedulesMock.mockResolvedValue(apiOk([SCHEDULE]));
    scheduleDeleteMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => ({
      schedules: useLibrarySchedules(),
      remove: useDeleteSchedule(),
    }));
    await vi.waitFor(() => expect(result.current.schedules.isSuccess).toBe(true));
    const calls = schedulesMock.mock.calls.length;

    await result.current.remove.mutateAsync("lib-1");

    expect(scheduleDeleteMock).toHaveBeenCalledWith("lib-1");
    await vi.waitFor(() => expect(schedulesMock.mock.calls.length).toBeGreaterThan(calls));
  });
});
