import { beforeEach, describe, expect, it, vi } from "vitest";
import { waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { renderHookWithProvider } from "@/test/render-page";
import {
  useCreateManualRequest,
  useMyRequests,
  useRequestPreview,
  useRequestSearch,
  useWithdrawRequest,
} from "@/features/requests/hooks/use-requests";
import {
  useAdminRequests,
  usePendingRequestCount,
  useResolveRequest,
} from "@/features/requests/hooks/use-admin-requests";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const mocks = createClientMocks(clientRef.current!);
const searchMock = mocks("requests.search.get");
const previewMock = mocks("requests.preview.get");
const mineMock = mocks("requests.list.get");
const createMock = mocks("requests.list.post");
const manualMock = mocks("requests.manual.post");
const deleteMock = mocks("requests.deleteById.delete");
const adminListMock = mocks("requests.admin.list.get");
const resolveMock = mocks("requests.admin.resolve.post");

const emptyPage = { items: [], total: 0, page: 0, per_page: 20 };

beforeEach(() => {
  for (const mock of [
    searchMock,
    previewMock,
    mineMock,
    createMock,
    manualMock,
    deleteMock,
    adminListMock,
    resolveMock,
  ]) {
    mock.mockReset();
  }
  searchMock.mockResolvedValue(apiOk([]));
  previewMock.mockResolvedValue(apiOk({}));
  mineMock.mockResolvedValue(apiOk(emptyPage));
  createMock.mockResolvedValue(apiOk({}));
  manualMock.mockResolvedValue(apiOk({}));
  deleteMock.mockResolvedValue({ data: undefined, error: undefined, response: new Response() });
  adminListMock.mockResolvedValue(apiOk({ ...emptyPage, pending_count: 2 }));
  resolveMock.mockResolvedValue(apiOk({}));
});

describe("request hooks", () => {
  it("does not search until the submitted query has two characters", async () => {
    renderHookWithProvider(() => useRequestSearch("movie", "i"));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(searchMock).not.toHaveBeenCalled();
  });

  it("searches the provider for a submitted query", async () => {
    const { result } = renderHookWithProvider(() => useRequestSearch("movie", "Inception"));
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(searchMock).toHaveBeenCalledWith({ query: "Inception", media_type: "movie" });
  });

  it("previews only a selected candidate", async () => {
    const { result } = renderHookWithProvider(() =>
      useRequestPreview({
        provider: "tmdb",
        providerId: "tmdb-movie-27205",
        mediaType: "movie",
      }),
    );
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(previewMock).toHaveBeenCalledWith({
      provider: "tmdb",
      provider_id: "tmdb-movie-27205",
      media_type: "movie",
    });
  });

  it("lists the caller's page and withdraws by id", async () => {
    const mine = renderHookWithProvider(() => useMyRequests(0));
    await waitFor(() => expect(mine.result.current.isSuccess).toBe(true));
    expect(mineMock).toHaveBeenCalledWith({ page: 0, per_page: 20 });

    const withdraw = renderHookWithProvider(() => useWithdrawRequest());
    await withdraw.result.current.mutateAsync("req-1");
    expect(deleteMock).toHaveBeenCalledWith("req-1");
  });

  it("creates a manual request with title and description", async () => {
    const { result } = renderHookWithProvider(() => useCreateManualRequest());
    await result.current.mutateAsync({ title: "Rare film", description: "1999" });
    expect(manualMock).toHaveBeenCalledWith({ title: "Rare film", description: "1999" });
  });

  it("lists the admin inbox and resolves a request", async () => {
    const list = renderHookWithProvider(() => useAdminRequests("pending", 0));
    await waitFor(() => expect(list.result.current.isSuccess).toBe(true));
    expect(adminListMock).toHaveBeenCalledWith({
      status: "pending",
      page: 0,
      per_page: 20,
    });

    const resolve = renderHookWithProvider(() => useResolveRequest());
    await resolve.result.current.mutateAsync({ id: "req-1", action: "exists" });
    expect(resolveMock).toHaveBeenCalledWith("req-1", { action: "exists" });
  });

  it("reads the pending count from the inbox response", async () => {
    const { result } = renderHookWithProvider(() => usePendingRequestCount());
    await waitFor(() => expect(result.current.data).toBe(2));
    expect(adminListMock).toHaveBeenCalledWith({
      status: "pending",
      page: 0,
      per_page: 1,
    });
  });
});
