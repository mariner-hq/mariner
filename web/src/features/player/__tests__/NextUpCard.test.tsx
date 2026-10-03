import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { NextUpCard } from "@/features/player/components/NextUpCard";
import { mockBackdrop } from "@/lib/art";
import { strings } from "@/lib/strings";

describe("NextUpCard", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  const nextUp = {
    title: "Example Title",
    episodeLabel: "S3:E5",
    episodeName: "Example Title",
    durationMinutes: 45,
    backdropSeed: "example_title-s3e4",
  };

  it("renders the up-next card with the episode title", () => {
    render(
      <NextUpCard
        title={nextUp.title}
        episodeLabel={nextUp.episodeLabel}
        episodeName={nextUp.episodeName}
        durationMinutes={nextUp.durationMinutes}
        backdropUrl={mockBackdrop(nextUp.backdropSeed)}
        autoplay={false}
        countdownSeconds={10}
        onAutoplayChange={vi.fn()}
        onPlay={vi.fn()}
        onClose={vi.fn()}
        onCountdownEnd={vi.fn()}
      />,
    );

    expect(screen.getByText(strings.player.upNext)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: nextUp.title })).toBeInTheDocument();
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
        title={nextUp.title}
        episodeLabel={nextUp.episodeLabel}
        episodeName={nextUp.episodeName}
        durationMinutes={nextUp.durationMinutes}
        backdropUrl={mockBackdrop(nextUp.backdropSeed)}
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
        title={nextUp.title}
        episodeLabel={nextUp.episodeLabel}
        episodeName={nextUp.episodeName}
        durationMinutes={nextUp.durationMinutes}
        backdropUrl={mockBackdrop(nextUp.backdropSeed)}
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

  it("counts down from the configured wait, and hides it when autoplay is off", () => {
    const { rerender } = render(
      <NextUpCard
        title={nextUp.title}
        episodeLabel={nextUp.episodeLabel}
        episodeName={nextUp.episodeName}
        durationMinutes={nextUp.durationMinutes}
        backdropUrl={mockBackdrop(nextUp.backdropSeed)}
        autoplay
        countdownSeconds={25}
        onAutoplayChange={vi.fn()}
        onPlay={vi.fn()}
        onClose={vi.fn()}
        onCountdownEnd={vi.fn()}
      />,
    );
    expect(screen.getByText(strings.player.startingIn(25))).toBeInTheDocument();

    rerender(
      <NextUpCard
        title={nextUp.title}
        episodeLabel={nextUp.episodeLabel}
        episodeName={nextUp.episodeName}
        durationMinutes={nextUp.durationMinutes}
        backdropUrl={mockBackdrop(nextUp.backdropSeed)}
        autoplay={false}
        countdownSeconds={25}
        onAutoplayChange={vi.fn()}
        onPlay={vi.fn()}
        onClose={vi.fn()}
        onCountdownEnd={vi.fn()}
      />,
    );
    expect(screen.queryByText(strings.player.startingIn(25))).not.toBeInTheDocument();
  });
});
