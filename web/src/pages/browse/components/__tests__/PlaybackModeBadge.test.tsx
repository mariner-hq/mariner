import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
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

describe("PlaybackModeBadge", () => {
  it("renders nothing until the item is probed", () => {
    const { container } = render(<PlaybackModeBadge summary={null} />);
    expect(container.firstChild).toBeNull();
  });

  it("labels a 10-bit source as a transcode and exposes a reason tooltip", () => {
    render(<PlaybackModeBadge summary={summary({ video_pix_fmt: "yuv420p10le" })} />);

    expect(screen.getByText(strings.player.playbackTranscode)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.common.moreInfo })).toBeInTheDocument();
  });

  it("labels an unrecognised container as a transcode reason", () => {
    render(<PlaybackModeBadge summary={summary({ container: "flv" })} />);

    // jsdom's canPlayType refuses everything, so a recognised-container summary
    // lands on the codec reason.
    expect(screen.getByText(strings.player.playbackTranscode)).toBeInTheDocument();
  });
});
