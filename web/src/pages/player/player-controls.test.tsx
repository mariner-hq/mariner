import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { PlayerControls } from "@/pages/player/player-controls";
import { strings } from "@/lib/strings";

describe("PlayerControls", () => {
  it("renders the transport controls and seek bar", () => {
    render(
      <PlayerControls
        playing
        position={754}
        duration={2_590}
        buffered={1_000}
        previewSeed="example_title-s3e4"
        volume={80}
        muted={false}
        isFullscreen={false}
        onTogglePlay={vi.fn()}
        onSeek={vi.fn()}
        onVolumeChange={vi.fn()}
        onToggleMute={vi.fn()}
        onOpenSettings={vi.fn()}
        onOpenSubtitles={vi.fn()}
        onTogglePip={vi.fn()}
        onToggleFullscreen={vi.fn()}
        onReplay={vi.fn()}
        onForward={vi.fn()}
      />,
    );

    expect(screen.getByRole("slider", { name: strings.player.seek })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.player.pause })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.player.settings })).toBeInTheDocument();
  });
});
