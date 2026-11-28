import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";
import { DownloadDialog } from "@/components/downloads/DownloadDialog";
import { mockItems } from "@/lib/mock";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);
const tiersMock = mocks("downloads.items.download.options.get");
const tracksMock = mocks("subtitles.items.subtitles.get");
const startMock = mocks("downloads.items.download.post");

describe("DownloadDialog", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    tiersMock.mockResolvedValue(
      apiOk({
        tiers: [
          { name: "1080p", width: 1920, height: 1080, video_bitrate_kbps: 5000 },
          { name: "720p", width: 1280, height: 720, video_bitrate_kbps: 2800 },
        ],
        codecs: [{ video_codec: "h264", container: "mp4", label: "H.264" }],
        original: {
          filename: "The Silent Void.mkv",
          size_bytes: 5_000_000_000,
          content_type: "video/x-matroska",
          container: "matroska",
          video_codec: "hevc",
          audio_codec: "aac",
          duration_seconds: 6900,
        },
      }),
    );
    tracksMock.mockResolvedValue(apiOk([]));
  });

  it("shows the item title and starts a download with the effective tier", async () => {
    startMock.mockResolvedValue(apiOk({ id: "dl-1" }));
    renderWithProvider(<DownloadDialog item={mockItems[0]} onClose={() => {}} />);

    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    // Wait for the tiers to load (the Start button enables once they do).
    const start = await screen.findByRole("button", { name: "Start download" });
    await vi.waitFor(() => expect(start).toBeEnabled());
    fireEvent.click(start);

    await vi.waitFor(() => expect(startMock).toHaveBeenCalledTimes(1));
    expect(startMock.mock.calls[0][1]).toMatchObject({
      tier: "720p",
      video_codec: "h264",
      subtitle_track_id: null,
    });
  });

  it("surfaces an error when the options cannot be loaded", async () => {
    tiersMock.mockRejectedValue(new Error("boom"));
    renderWithProvider(<DownloadDialog item={mockItems[0]} onClose={() => {}} />);

    expect(await screen.findByText("Couldn't load download options.")).toBeInTheDocument();
  });
});
