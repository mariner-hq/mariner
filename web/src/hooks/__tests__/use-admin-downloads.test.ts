import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHook } from "@testing-library/react";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { useAdminDownloads, useDeleteAdminDownload } from "@/hooks/use-admin-downloads";
import { adminDownloadKeys, systemKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type AdminDownloadResponse = components["schemas"]["AdminDownloadResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const adminListGetMock = mocks("downloads.admin.list.get");
const adminDeleteMock = mocks("downloads.admin.deleteById.delete");

const DOWNLOADS: AdminDownloadResponse[] = [
  {
    id: "dl-1",
    item_id: "item-1",
    title: "Example Title",
    size: 2_000,
    file_exists: true,
    status: "ready",
    created_at: 1_700_000_000,
    expires_at: 1_800_000_000,
    user_id: "u-1",
    username: "ahmed",
    device_id: "dev-1",
    device_label: "Chrome · Linux",
    estimated_bytes: 4_000_000,
    ready: true,
    tier_name: "1080p",
    container: "mp4",
    video_codec: "h264",
  },
];

/** Wrapper exposing the QueryClient so cache behavior can be asserted. */
function createWrapper(queryClient: QueryClient) {
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

beforeEach(() => {
  adminListGetMock.mockReset();
  adminDeleteMock.mockReset();
});

describe("use-admin-downloads hooks", () => {
  it("useAdminDownloads returns the admin download rows", async () => {
    adminListGetMock.mockResolvedValue(apiOk(DOWNLOADS));

    const { result } = renderHookWithProvider(() => useAdminDownloads());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(DOWNLOADS);
  });

  it("useDeleteAdminDownload deletes by id and invalidates the list and storage", async () => {
    adminDeleteMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useDeleteAdminDownload(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync("dl-1");

    expect(adminDeleteMock).toHaveBeenCalledWith("dl-1");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: adminDownloadKeys.all });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: systemKeys.storage });
  });

  it("useDeleteAdminDownload surfaces a failed delete as an error", async () => {
    adminDeleteMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "download not found" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => useDeleteAdminDownload());
    await expect(result.current.mutateAsync("dl-1")).rejects.toMatchObject({ code: "not_found" });

    expect(adminDeleteMock).toHaveBeenCalledWith("dl-1");
  });
});
