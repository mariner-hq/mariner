import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { useDownloadOptions, useDownloads } from "@/hooks/use-downloads";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const downloadsListMock = mocks("downloads.list.get");

/** Real `DownloadResponse` rows (MAR-046): id / file_size / expires_at. */
const DOWNLOADS = [
  {
    id: "dl-1",
    user_id: "u-1",
    media_item_id: "item-1",
    device_id: "dev-1",
    file_size: 1_230_000_000,
    created_at: 1_700_000_000,
    expires_at: 1_700_086_400,
  },
];

beforeEach(() => {
  downloadsListMock.mockReset();
});

describe("use-download hooks", () => {
  it("useDownloads requests the active downloads and maps them to the page's row shape", async () => {
    downloadsListMock.mockResolvedValue(apiOk(DOWNLOADS));

    const { result } = renderHookWithProvider(() => useDownloads());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(downloadsListMock).toHaveBeenCalledWith({});
    expect(result.current.data).toEqual([
      {
        id: "dl-1",
        title: "",
        quality: "720p",
        sizeBytes: 1_230_000_000,
        progress: 100,
        status: "done",
        expiresAt: 1_700_086_400,
      },
    ]);
  });

  it("useDownloadOptions returns quality and device choices", () => {
    const { result } = renderHookWithProvider(() => useDownloadOptions());
    expect(result.current.data?.qualities.length).toBeGreaterThan(0);
    expect(result.current.data?.devices).toBeDefined();
  });
});
