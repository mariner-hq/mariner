import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { PartyPauseCard } from "@/features/player/components/party/PartyPauseCard";
import { strings } from "@/lib/strings";

/** Stand-in for the center play button while a party is paused; the shell only mounts it in party mode. */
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
    // Paused copy follows the item kind, never a hardcoded "movie".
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
