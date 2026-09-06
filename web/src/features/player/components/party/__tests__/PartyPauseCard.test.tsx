import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { PartyPauseCard } from "@/features/player/components/party/PartyPauseCard";
import { strings } from "@/lib/strings";

/**
 * The unified party-paused control (MAR-049): while a participant paused the
 * room, this card replaces the plain center play button — one two-line
 * control ("who paused 🎬" over a Resume-together CTA) — so there is no
 * separate bottom pill to reconcile. Solo playback never renders it (the
 * shell only mounts it in party mode).
 */
describe("PartyPauseCard", () => {
  it("names the actor who paused and resumes via the CTA", () => {
    const onResume = vi.fn();
    render(<PartyPauseCard actorName="Mom" pausedByMe={false} chromeVisible onResume={onResume} />);

    expect(screen.getByText(strings.party.pausedBy("Mom"))).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.party.resumeTogether }));
    expect(onResume).toHaveBeenCalledTimes(1);
  });

  it("reads as the caller's own pause when they paused", () => {
    render(<PartyPauseCard actorName="Mom" pausedByMe chromeVisible onResume={() => {}} />);
    expect(screen.getByText(strings.party.youPaused)).toBeInTheDocument();
    expect(screen.queryByText(strings.party.pausedBy("Mom"))).not.toBeInTheDocument();
  });

  it("reads 'episode' instead of 'movie' while a TV episode plays", () => {
    // A party can watch a movie or a TV episode — the paused copy follows the
    // item kind, never a hardcoded "movie" (the round-9 report).
    const { rerender } = render(
      <PartyPauseCard actorName="Mom" pausedByMe={false} isEpisode chromeVisible onResume={() => {}} />,
    );
    expect(screen.getByText(strings.party.pausedEpisodeBy("Mom"))).toBeInTheDocument();
    expect(screen.queryByText(strings.party.pausedBy("Mom"))).not.toBeInTheDocument();

    rerender(<PartyPauseCard actorName="Mom" pausedByMe isEpisode chromeVisible onResume={() => {}} />);
    expect(screen.getByText(strings.party.youPausedEpisode)).toBeInTheDocument();
    expect(screen.queryByText(strings.party.youPaused)).not.toBeInTheDocument();
  });
});
