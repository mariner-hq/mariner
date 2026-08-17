import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { PlayerControls } from "@/pages/player/PlayerControls";
import { strings } from "@/lib/strings";
import type { TrickplayManifest } from "@/lib/trickplay";

const trickplay: TrickplayManifest = {
  sprite_url: "/api/v1/items/item-1/trickplay/sprite.jpg",
  thumb_width: 320,
  thumb_height: 180,
  tile_columns: 2,
  tile_rows: 1,
  interval_seconds: 10,
  frame_count: 2,
  frames: [],
};

describe("PlayerControls", () => {
  it("renders the transport controls and seek bar", () => {
    render(
      <PlayerControls
        playing
        position={754}
        duration={2_590}
        buffered={1_000}
        trickplay={trickplay}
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
