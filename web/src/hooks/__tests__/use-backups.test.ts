import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { FakeEventSource } from "@/test/mocks/event-source";
import { apiOk } from "@/test/api";
import { useBackups, useCreateBackup, useDeleteBackup, useRestoreBackup } from "@/hooks/use-backups";
import { backupKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type BackupResponse = components["schemas"]["BackupResponse"];
type RestoreAcceptedResponse = components["schemas"]["RestoreAcceptedResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const listGetMock = mocks("backups.list.get");
const listPostMock = mocks("backups.list.post");
const deleteMock = mocks("backups.deleteById.delete");
const restoreMock = mocks("backups.restore.post");

const BACKUP: BackupResponse = {
  id: "backup-1",
  file_name: "mariner-2026-08-15.sqlite.gz",
  size_bytes: 4_096,
  created_at: 1_700_000_000,
  created_by: "admin",
};

const RESTORE_ACCEPTED: RestoreAcceptedResponse = {
  restart_required: true,
  message: "restore will be applied on the next restart",
};

/** Wrapper exposing the QueryClient so cache behavior can be asserted. */
function createWrapper(queryClient: QueryClient) {
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

beforeEach(() => {
  listGetMock.mockReset();
  listPostMock.mockReset();
  deleteMock.mockReset();
  restoreMock.mockReset();
  // `useBackups` subscribes to the SSE feed for live refresh; jsdom has no
  // EventSource.
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("use-backups hooks", () => {
  it("useBackups returns the backup rows", async () => {
    listGetMock.mockResolvedValue(apiOk([BACKUP]));

    const { result } = renderHookWithProvider(() => useBackups());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual([BACKUP]);
  });

  it("useBackups surfaces a fetch error", async () => {
    listGetMock.mockRejectedValue({ code: "internal", message: "database unavailable" });

    const { result } = renderHookWithProvider(() => useBackups());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));

    expect(result.current.data).toBeUndefined();
  });

  it("useCreateBackup posts and invalidates the list", async () => {
    listPostMock.mockResolvedValue(apiOk(BACKUP));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useCreateBackup(), { wrapper: createWrapper(queryClient) });
    const created = await result.current.mutateAsync();

    expect(listPostMock).toHaveBeenCalledTimes(1);
    expect(created).toEqual(BACKUP);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: backupKeys.all });
  });

  it("useDeleteBackup deletes by id and invalidates the list", async () => {
    deleteMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useDeleteBackup(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync("backup-1");

    expect(deleteMock).toHaveBeenCalledWith("backup-1");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: backupKeys.all });
  });

  it("useDeleteBackup surfaces a failed delete as an error", async () => {
    deleteMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "backup not found" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => useDeleteBackup());
    await expect(result.current.mutateAsync("backup-1")).rejects.toMatchObject({ code: "not_found" });

    expect(deleteMock).toHaveBeenCalledWith("backup-1");
  });

  it("useRestoreBackup posts the restore request and invalidates the list", async () => {
    restoreMock.mockResolvedValue(apiOk(RESTORE_ACCEPTED));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useRestoreBackup(), { wrapper: createWrapper(queryClient) });
    const accepted = await result.current.mutateAsync("backup-1");

    expect(restoreMock).toHaveBeenCalledWith("backup-1");
    expect(accepted).toEqual(RESTORE_ACCEPTED);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: backupKeys.all });
  });

  it("useBackups invalidates the list on a backup event and on reconnect", () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    renderHook(() => useBackups(), { wrapper: createWrapper(queryClient) });
    invalidateSpy.mockClear();

    FakeEventSource.instances[0].emit("backup.created", { backup_id: "backup-2" });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: backupKeys.all });

    invalidateSpy.mockClear();
    FakeEventSource.instances[0].reconnect();
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: backupKeys.all });
  });
});
