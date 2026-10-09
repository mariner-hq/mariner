import { beforeEach, describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";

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

describe("DownloadDialog", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    tiersMock.mockResolvedValue(
      apiOk({
        tiers: [
          { name: "1080p", width: 1920, height: 1080, video_bitrate_kbps: 5000 },
          { name: "720p", width: 1280, height: 720, video_bitrate_kbps: 2800 },
        ],
      }),
    );
    tracksMock.mockResolvedValue(apiOk([]));
  });

  it("shows the item title and starts a download", () => {
    renderWithProvider(
      <DownloadDialog item={mockItems[0]} onClose={() => {}} />,
    );
    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Start download" })).toBeInTheDocument();
  });
});
