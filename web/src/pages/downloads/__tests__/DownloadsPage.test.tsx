import { beforeEach, describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";

import { createClientMocks } from "@/test/mocks/client";
import type { createClientMockShape } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import { DownloadsPage } from "../DownloadsPage";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", async () => {
  const { createClientMockShape: shapeFactory } = await import("@/test/mocks/client");
  const shape = shapeFactory();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);
const listMock = mocks("downloads.page.get");

const DOWNLOAD = {
  id: "dl-1",
  user_id: "u-1",
  media_item_id: "item-1",
  title: "Example Title",
  device_label: "Chrome · Linux",
  status: "ready",
  job_id: "job-1",
  progress: { done: 100, total: 100, unit: "us", percent: 100, rate: 1 },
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
};

describe("DownloadsPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders the user's downloads from the API", async () => {
    listMock.mockResolvedValue(apiOk({ items: [DOWNLOAD], offset: 0, limit: 20, has_more: false }));
    renderWithProvider(<DownloadsPage />);
    expect(await screen.findByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText(/1080p/)).toBeInTheDocument();
  });

  it("renders a ready row with no expiry as 'No expiry'", async () => {
    listMock.mockResolvedValue(apiOk({ items: [{ ...DOWNLOAD, expires_at: null }], offset: 0, limit: 20, has_more: false }));
    renderWithProvider(<DownloadsPage />);
    expect(await screen.findByText(/No expiry/)).toBeInTheDocument();
  });

  it("shows the empty state when there are no downloads", async () => {
    listMock.mockResolvedValue(apiOk({ items: [], offset: 0, limit: 20, has_more: false }));
    renderWithProvider(<DownloadsPage />);
    expect(await screen.findByText(strings.downloads.emptyTitle)).toBeInTheDocument();
  });

  it("shows an error state when the list fails", async () => {
    listMock.mockRejectedValue(new Error("boom"));
    renderWithProvider(<DownloadsPage />);
    expect(await screen.findByText(strings.downloads.downloadsFailed)).toBeInTheDocument();
  });
});
