import { afterEach, describe, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { NextUpCard } from "@/pages/player/NextUpCard";
import { mockBackdrop } from "@/lib/art";
import { mockNextUp } from "@/lib/mock";
import { strings } from "@/lib/strings";

describe("NextUpCard", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("renders the up-next card with the episode title", () => {
    render(
      <NextUpCard
        title={mockNextUp.title}
        episodeLabel={mockNextUp.episodeLabel}
        episodeName={mockNextUp.episodeName}
        durationMinutes={mockNextUp.durationMinutes}
        backdropUrl={mockBackdrop(mockNextUp.backdropSeed)}
        autoplay={false}
        countdownSeconds={10}
        onAutoplayChange={vi.fn()}
        onPlay={vi.fn()}
        onClose={vi.fn()}
        onCountdownEnd={vi.fn()}
      />,
    );

    expect(screen.getByText(strings.player.upNext)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: mockNextUp.title })).toBeInTheDocument();
  });

  it("opts back into pointer events so the player's pointer-transparent shell can't swallow its buttons", () => {
    // The card renders inside PlayerShell, whose root is pointer-events-none;
    // an overlay that doesn't set pointer-events-auto inherits `none` and its
    // buttons become unclickable in the real browser.
    const { container } = render(
      <NextUpCard
        title={mockNextUp.title}
        episodeLabel={mockNextUp.episodeLabel}
        episodeName={mockNextUp.episodeName}
        durationMinutes={mockNextUp.durationMinutes}
        backdropUrl={mockBackdrop(mockNextUp.backdropSeed)}
        autoplay={false}
        countdownSeconds={10}
        onAutoplayChange={vi.fn()}
        onPlay={vi.fn()}
        onClose={vi.fn()}
        onCountdownEnd={vi.fn()}
      />,
    );

    // The component's root IS the full-screen overlay — it must opt back into
    // pointer events for its buttons to work inside the player shell.
    expect((container.firstChild as HTMLElement).className).toContain("pointer-events-auto");
  });

  it("fires onCountdownEnd exactly once when the countdown reaches zero", () => {
    vi.useFakeTimers();
    const onCountdownEnd = vi.fn();
    render(
      <NextUpCard
        title={mockNextUp.title}
        episodeLabel={mockNextUp.episodeLabel}
        episodeName={mockNextUp.episodeName}
        durationMinutes={mockNextUp.durationMinutes}
        backdropUrl={mockBackdrop(mockNextUp.backdropSeed)}
        autoplay
        countdownSeconds={2}
        onAutoplayChange={vi.fn()}
        onPlay={vi.fn()}
        onClose={vi.fn()}
        onCountdownEnd={onCountdownEnd}
      />,
    );

    act(() => {
      vi.advanceTimersByTime(2_000);
    });
    expect(onCountdownEnd).toHaveBeenCalledTimes(1);

    // Further ticks do not re-fire it.
    act(() => {
      vi.advanceTimersByTime(3_000);
    });
    expect(onCountdownEnd).toHaveBeenCalledTimes(1);
  });
});
