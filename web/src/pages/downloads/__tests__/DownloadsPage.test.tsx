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
const listMock = mocks("downloads.list.get");

const DOWNLOAD = {
  id: "dl-1",
  user_id: "u-1",
  media_item_id: "item-1",
  title: "The Silent Void",
  device_id: "dev-1",
  file_size: 1_230_000_000,
  tier_name: "1080p",
  subtitle_track_id: "sub-1",
  created_at: 1_700_000_000,
  expires_at: 1_700_086_400,
};

describe("DownloadsPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders the user's downloads from the API", async () => {
    listMock.mockResolvedValue(apiOk([DOWNLOAD]));
    renderWithProvider(<DownloadsPage />);
    expect(await screen.findByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByText(/1080p/)).toBeInTheDocument();
  });

  it("shows the empty state when there are no downloads", async () => {
    listMock.mockResolvedValue(apiOk([]));
    renderWithProvider(<DownloadsPage />);
    expect(await screen.findByText(strings.downloads.emptyTitle)).toBeInTheDocument();
  });

  it("shows an error state when the list fails", async () => {
    listMock.mockRejectedValue(new Error("boom"));
    renderWithProvider(<DownloadsPage />);
    expect(await screen.findByText(strings.downloads.downloadsFailed)).toBeInTheDocument();
  });
});
