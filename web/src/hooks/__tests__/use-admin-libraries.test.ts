import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import {
  useAdminLibraries,
  useBackupState,
  useDuplicates,
  useLibrarySchedules,
  useScanState,
  useStorageHealth,
} from "@/hooks/use-admin-libraries";

describe("use-admin-library hooks", () => {
  it("useAdminLibraries returns the libraries", () => {
    const { result } = renderHookWithProvider(() => useAdminLibraries());
    expect((result.current.data ?? []).length).toBeGreaterThan(0);
  });

  it("useLibrarySchedules returns a schedule per library", () => {
    const { result } = renderHookWithProvider(() => useLibrarySchedules());
    const schedules = result.current.data ?? [];
    expect(schedules.length).toBeGreaterThan(0);
    expect(schedules.every((schedule) => schedule.libraryId.length > 0)).toBe(true);
  });

  it("useScanState returns scan progress", () => {
    const { result } = renderHookWithProvider(() => useScanState());
    expect(result.current.data?.total).toBeGreaterThan(0);
  });

  it("useStorageHealth returns per-library usage", () => {
    const { result } = renderHookWithProvider(() => useStorageHealth());
    expect(result.current.data?.perLibrary.length).toBeGreaterThan(0);
  });

  it("useDuplicates returns duplicate groups", () => {
    const { result } = renderHookWithProvider(() => useDuplicates());
    const groups = result.current.data ?? [];
    expect(groups.length).toBeGreaterThan(0);
    expect(groups.every((group) => group.itemIds.length >= 2)).toBe(true);
  });

  it("useBackupState returns the backup snapshot", () => {
    const { result } = renderHookWithProvider(() => useBackupState());
    expect(result.current.data?.scheduleEnabled).toBe(true);
  });
});
