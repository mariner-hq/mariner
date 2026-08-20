import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { PlayerErrorOverlay } from "@/features/player/components/PlayerErrorOverlay";
import { strings } from "@/lib/strings";

describe("PlayerErrorOverlay", () => {
  it("renders the buffering message as an announced live status", () => {
    render(<PlayerErrorOverlay variant="buffering" />);

    // The status region announces itself to screen readers (role="status" = a
    // polite live region). jsdom can't distinguish the animated spinner from
    // the failure icon, so the visual is asserted structurally by the
    // component, not by the test.
    expect(screen.getByText(strings.player.buffering)).toBeInTheDocument();
    expect(screen.getByRole("status")).toBeInTheDocument();
  });

  it("renders the play-failure message", () => {
    render(<PlayerErrorOverlay variant="failure" />);

    expect(screen.getByText(strings.player.playFailure)).toBeInTheDocument();
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("prefers an explicit message over the variant default", () => {
    render(<PlayerErrorOverlay variant="failure" message={strings.player.hlsSessionFailed} />);

    expect(screen.getByText(strings.player.hlsSessionFailed)).toBeInTheDocument();
    expect(screen.queryByText(strings.player.playFailure)).not.toBeInTheDocument();
  });

  it("renders action children so a retry affordance can live on the overlay", () => {
    render(
      <PlayerErrorOverlay variant="failure">
        <button type="button">{strings.player.retry}</button>
      </PlayerErrorOverlay>,
    );

    expect(screen.getByRole("button", { name: strings.player.retry })).toBeInTheDocument();
  });
});
