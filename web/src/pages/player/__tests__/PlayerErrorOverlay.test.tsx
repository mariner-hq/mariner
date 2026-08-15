import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { PlayerErrorOverlay } from "@/pages/player/PlayerErrorOverlay";
import { strings } from "@/lib/strings";

describe("PlayerErrorOverlay", () => {
  it("renders the buffering message", () => {
    render(<PlayerErrorOverlay variant="buffering" />);

    expect(screen.getByText(strings.player.buffering)).toBeInTheDocument();
  });

  it("renders the play-failure message", () => {
    render(<PlayerErrorOverlay variant="failure" />);

    expect(screen.getByText(strings.player.playFailure)).toBeInTheDocument();
  });
});
