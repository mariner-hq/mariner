import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { NextUpCard } from "@/features/player/components/NextUpCard";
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

  it("keeps its controls interactive inside the pointer-transparent player shell", () => {
    // The card renders inside PlayerShell, whose root is pointer-events-none;
    // the overlay opts back in so its buttons stay clickable in a real
    // browser. jsdom can't hit-test, so assert the user-facing behavior: the
    // controls fire their handlers.
    const onPlay = vi.fn();
    const onClose = vi.fn();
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
        onPlay={onPlay}
        onClose={onClose}
        onCountdownEnd={vi.fn()}
      />,
    );

    expect(container.firstChild).not.toBeNull();
    fireEvent.click(screen.getByRole("button", { name: strings.detail.play }));
    expect(onPlay).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: strings.player.close }));
    expect(onClose).toHaveBeenCalledTimes(1);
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
