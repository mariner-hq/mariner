import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { PlaybackModeBadge } from "@/pages/browse/components/PlaybackModeBadge";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

function summary(overrides: Partial<TechnicalSummary> = {}): TechnicalSummary {
  return {
    container: "matroska",
    video_codec: "h264",
    audio_codec: "aac",
    video_pix_fmt: "yuv420p",
    created_at: 0,
    updated_at: 0,
    ...overrides,
  };
}

function renderBadge(value: TechnicalSummary) {
  render(<PlaybackModeBadge summary={value} />);
  fireEvent.focus(screen.getByRole("button", { name: strings.common.moreInfo }));
  return screen.getByRole("tooltip");
}

describe("PlaybackModeBadge", () => {
  it("renders nothing until the item is probed", () => {
    const { container } = render(<PlaybackModeBadge summary={null} />);
    expect(container.firstChild).toBeNull();
  });

  it("labels a 10-bit source as a transcode and explains why", () => {
    const tooltip = renderBadge(summary({ video_pix_fmt: "yuv420p10le" }));
    expect(screen.getByText(strings.player.playbackTranscode)).toBeInTheDocument();
    expect(tooltip).toHaveTextContent(strings.player.reasonHighBitDepth);
  });

  it("explains a remuxable container the browser refuses as a codec gap", () => {
    // jsdom's canPlayType refuses everything, so flv lands on the codec reason.
    const tooltip = renderBadge(summary({ container: "flv" }));
    expect(tooltip).toHaveTextContent(strings.player.reasonCodecUnsupported);
  });

  it("explains a container the player can neither play nor remux as a container gap", () => {
    const tooltip = renderBadge(summary({ container: "ogg" }));
    expect(tooltip).toHaveTextContent(strings.player.reasonContainerUnsupported);
  });
});
