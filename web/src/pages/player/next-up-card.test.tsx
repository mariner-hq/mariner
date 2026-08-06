import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { NextUpCard } from "@/pages/player/next-up-card";
import { mockBackdrop } from "@/lib/art";
import { mockNextUp } from "@/lib/mock";
import { strings } from "@/lib/strings";

describe("NextUpCard", () => {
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
});
