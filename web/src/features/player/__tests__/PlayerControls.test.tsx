import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { PlayerPositionContext, type PlayerPositionContextValue } from "@/features/player/hooks/use-player";
import { PlayerControls } from "@/features/player/components/PlayerControls";
import { strings } from "@/lib/strings";
import type { TrickplayManifest } from "@/features/player/lib/trickplay";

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

const POSITION: PlayerPositionContextValue = { position: 754, buffered: 1_000, duration: 2_590, sessionStart: 0 };

/** PlayerControls reads its telemetry from context — wrap every render. */
function withPosition(ui: ReactNode) {
  return <PlayerPositionContext.Provider value={POSITION}>{ui}</PlayerPositionContext.Provider>;
}

describe("PlayerControls", () => {
  it("renders the transport controls and seek bar", () => {
    render(
      withPosition(
        <PlayerControls
          playing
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
      ),
    );

    expect(screen.getByRole("slider", { name: strings.player.seek })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.player.pause })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.player.settings })).toBeInTheDocument();
  });

  it("keeps the volume popup open briefly after the pointer leaves (hover grace)", () => {
    vi.useFakeTimers();
    try {
      render(
        withPosition(
          <PlayerControls
            playing
            trickplay={null}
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
        ),
      );

      const muteButton = screen.getByRole("button", { name: strings.player.mute });
      const slider = screen.getByRole("slider", { name: strings.player.volume });
      const popup = slider.parentElement;
      expect(popup).not.toBeNull();
      expect(popup?.className).toContain("opacity-0");

      // Entering the region opens the popup instantly...
      fireEvent.mouseEnter(muteButton.parentElement as HTMLElement);
      expect(popup?.className).toContain("opacity-100");

      // ...leaving it does not close it instantly (the pointer still has
      // time to travel to the slider)...
      fireEvent.mouseLeave(muteButton.parentElement as HTMLElement);
      expect(popup?.className).toContain("opacity-100");

      // ...but it closes after the grace period.
      act(() => {
        vi.advanceTimersByTime(400);
      });
      expect(popup?.className).toContain("opacity-0");
    } finally {
      vi.useRealTimers();
    }
  });
});
