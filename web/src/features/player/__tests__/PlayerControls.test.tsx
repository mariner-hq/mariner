import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";

import { PlayerControls, type PlayerControlsProps } from "@/features/player/components/PlayerControls";
import { strings } from "@/lib/strings";

// The controls read telemetry from context; the seek bar is prop-driven, so a
// stable mock suffices.
vi.mock("@/features/player/hooks/use-player", () => ({
  usePlayerPosition: () => ({ position: 0, buffered: 0, duration: 100, sessionStart: 0, seekingDisabled: false }),
}));

function props(overrides: Partial<PlayerControlsProps> = {}): PlayerControlsProps {
  return {
    playing: false,
    trickplay: null,
    volume: 70,
    muted: false,
    isFullscreen: false,
    onTogglePlay: vi.fn(),
    onSeek: vi.fn(),
    onVolumeChange: vi.fn(),
    onToggleMute: vi.fn(),
    onOpenSettings: vi.fn(),
    onOpenSubtitles: vi.fn(),
    onToggleFullscreen: vi.fn(),
    onReplay: vi.fn(),
    onForward: vi.fn(),
    ...overrides,
  };
}

function volumePopup() {
  const slider = screen.getByRole("slider", { name: strings.player.volume, hidden: true });
  return slider.parentElement;
}

describe("PlayerControls", () => {
  it("disables only the unavailable episode direction", () => {
    const next = vi.fn();
    render(<PlayerControls {...props({ episodes: {
      previous: { status: "unavailable" }, next: { status: "ready", run: next },
      browser: { status: "ready", run: vi.fn() }, expanded: false,
    } })} />);
    expect(screen.getByRole("button", { name: strings.player.previousEpisode })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: strings.player.nextEpisode }));
    expect(next).toHaveBeenCalledOnce();
  });

  it("hides the volume popup from keyboard and screen readers while closed", () => {
    render(<PlayerControls {...props()} />);
    const popup = volumePopup();
    // A hidden control must not be focusable or announced by AT — opacity
    // alone would leave it reachable.
    expect(popup).toHaveAttribute("inert");
    expect(popup).toHaveAttribute("aria-hidden", "true");
  });

  it("opens the volume popup when the mute button receives focus (keyboard path)", () => {
    render(<PlayerControls {...props()} />);
    fireEvent.focus(screen.getByRole("button", { name: strings.player.mute }));
    const popup = volumePopup();
    expect(popup).not.toHaveAttribute("inert");
    expect(popup).not.toHaveAttribute("aria-hidden");
  });

  it("commits volume changes from the slider", () => {
    const onVolumeChange = vi.fn();
    render(<PlayerControls {...props({ onVolumeChange })} />);
    fireEvent.change(screen.getByRole("slider", { name: strings.player.volume, hidden: true }), {
      target: { value: "35" },
    });
    expect(onVolumeChange).toHaveBeenCalledWith(35);
  });
});
