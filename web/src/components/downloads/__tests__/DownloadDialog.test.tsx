import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";
import { DownloadDialog } from "@/components/downloads/DownloadDialog";
import { mockItems } from "@/lib/mock";
import { strings } from "@/lib/strings";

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
const technicalMock = mocks("items.technical_info.get");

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
          filename: "Example Title.mkv",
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

    expect(screen.getByText("Example Title")).toBeInTheDocument();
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

  it("offers burnable bitmap tracks and sends the selected track id", async () => {
    startMock.mockResolvedValue(apiOk({ id: "dl-1" }));
    tracksMock.mockResolvedValue(
      apiOk([
        {
          id: "sub-pgs",
          media_item_id: mockItems[0].id,
          language: "en",
          title: null,
          format: "hdmv_pgs_subtitle",
          source: "embedded",
          forced: false,
          is_default: false,
          servable: false,
          burnable: true,
          hearing_impaired: false,
          track_index: 2,
          created_at: 0,
          updated_at: 0,
        },
      ]),
    );
    renderWithProvider(<DownloadDialog item={mockItems[0]} onClose={() => {}} />);

    const select = await screen.findByLabelText("Burn in subtitles");
    // The option carries the honest burn-in note alongside the language.
    expect(screen.getByRole("option", { name: new RegExp(strings.player.subtitleBurnIn) })).toBeInTheDocument();
    fireEvent.change(select, { target: { value: "sub-pgs" } });
    const start = screen.getByRole("button", { name: "Start download" });
    await vi.waitFor(() => expect(start).toBeEnabled());
    fireEvent.click(start);

    await vi.waitFor(() => expect(startMock).toHaveBeenCalledTimes(1));
    expect(startMock.mock.calls[0][1]).toMatchObject({ subtitle_track_id: "sub-pgs" });
  });

  it("offers HDR for an HDR source when HEVC is chosen and sends hdr=true", async () => {
    startMock.mockResolvedValue(apiOk({ id: "dl-1" }));
    tiersMock.mockResolvedValue(
      apiOk({
        tiers: [{ name: "720p", width: 1280, height: 720, video_bitrate_kbps: 2800 }],
        codecs: [
          { video_codec: "h264", container: "mp4", label: "H.264" },
          { video_codec: "hevc", container: "mp4", label: "H.265 / HEVC" },
        ],
        hdr_available: true,
        original: null,
      }),
    );
    technicalMock.mockResolvedValue(
      apiOk({
        probe_state: "ok",
        probe_attempts: 0,
        probe_error: null,
        summary: {
          container: "matroska",
          video_codec: "hevc",
          audio_codec: "aac",
          container_format: "matroska",
          video_profile: "Main 10",
          video_pix_fmt: "yuv420p10le",
          color_transfer: "smpte2084",
          color_primaries: "bt2020",
          audio_channels: 2,
          audio_sample_rate: 48000,
          resolution_width: 3840,
          resolution_height: 2160,
          duration_seconds: 120,
          created_at: 0,
          updated_at: 0,
        },
        source_hdr: true,
        high_bit_depth: true,
        hdr_output_available: true,
        hdr_output_codec: "hevc",
        audio_tracks: [],
        subtitle_tracks: [],
      }),
    );
    renderWithProvider(<DownloadDialog item={mockItems[0]} onClose={() => {}} />);

    const more = await screen.findByRole("button", { name: strings.downloads.moreOptions });
    fireEvent.click(more);
    fireEvent.change(await screen.findByLabelText(strings.downloads.codec), {
      target: { value: "hevc" },
    });
    const checkbox = await screen.findByRole("checkbox", { name: strings.player.hdr });
    fireEvent.click(checkbox);
    const start = screen.getByRole("button", { name: "Start download" });
    await vi.waitFor(() => expect(start).toBeEnabled());
    fireEvent.click(start);

    await vi.waitFor(() => expect(startMock).toHaveBeenCalledTimes(1));
    expect(startMock.mock.calls[0][1]).toMatchObject({
      video_codec: "hevc",
      hdr: true,
    });
  });

  it("surfaces an error when the options cannot be loaded", async () => {
    tiersMock.mockRejectedValue(new Error("boom"));
    renderWithProvider(<DownloadDialog item={mockItems[0]} onClose={() => {}} />);

    expect(await screen.findByText("Couldn't load download options.")).toBeInTheDocument();
  });
});
