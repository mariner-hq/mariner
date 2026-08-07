import { afterEach, describe, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { NextUpCard } from "@/pages/player/next-up-card";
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
