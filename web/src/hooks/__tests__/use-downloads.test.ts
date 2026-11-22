import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import {
  useDeleteDownload,
  useDownloadOptions,
  useDownloads,
} from "@/hooks/use-downloads";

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
const tiersMock = mocks("downloads.items.download.options.get");
const deleteMock = mocks("downloads.deleteById.delete");

/** Real `DownloadResponse` rows: id / title / tier_name / file_size / expires_at. */
const DOWNLOADS = [
  {
    id: "dl-1",
    user_id: "u-1",
    media_item_id: "item-1",
    title: "The Silent Void",
    device_label: "Chrome · Linux",
    status: "ready",
    job_id: "job-1",
    progress: null,
    waiting_reason: null,
    tier_name: "1080p",
    container: "mp4",
    video_codec: "h264",
    audio_codec: "aac",
    subtitle_track_id: "sub-1",
    file_size: 1_230_000_000,
    estimated_bytes: 1_300_000_000,
    created_at: 1_700_000_000,
    ready_at: 1_700_000_100,
    expires_at: 1_700_086_400,
    error: null,
  },
];

beforeEach(() => {
  downloadsListMock.mockReset();
  tiersMock.mockReset();
});

describe("use-download hooks", () => {
  it("useDownloads maps rows to the page shape with the real title and tier", async () => {
    downloadsListMock.mockResolvedValue(apiOk(DOWNLOADS));

    const { result } = renderHookWithProvider(() => useDownloads());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(downloadsListMock).toHaveBeenCalledWith({});
    expect(result.current.data).toEqual([
      {
        id: "dl-1",
        title: "The Silent Void",
        status: "ready",
        quality: "1080p",
        format: "MP4 · H264",
        sizeBytes: 1_230_000_000,
        estimatedBytes: 1_300_000_000,
        progress: null,
        waitingReason: null,
        deviceLabel: "Chrome · Linux",
        expiresAt: 1_700_086_400,
        subtitleTrackId: "sub-1",
        error: null,
      },
    ]);
  });

  it("useDeleteDownload treats a 204 with no body as success", async () => {
    deleteMock.mockResolvedValue({
      data: undefined,
      error: undefined,
      response: new Response(null, { status: 204 }),
    });

    const { result } = renderHookWithProvider(() => useDeleteDownload());
    await result.current.mutateAsync("dl-1");
    expect(deleteMock).toHaveBeenCalledWith("dl-1");
  });

  it("useDownloadOptions fetches the item's available tiers", async () => {
    tiersMock.mockResolvedValue(
      apiOk({ tiers: [{ name: "720p", width: 1280, height: 720, video_bitrate_kbps: 2800 }] }),
    );

    const { result } = renderHookWithProvider(() => useDownloadOptions("item-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(tiersMock).toHaveBeenCalledWith("item-1");
    expect(result.current.data?.tiers[0]?.name).toBe("720p");
  });
});
