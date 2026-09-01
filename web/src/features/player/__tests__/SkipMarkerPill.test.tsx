import { afterEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { SkipMarkerPill } from "@/features/player/components/SkipMarkerPill";
import { strings } from "@/lib/strings";

const { useSkipMarkerMock } = vi.hoisted(() => ({
  useSkipMarkerMock: vi.fn(),
}));
vi.mock("@/features/player/hooks/use-skip-marker", () => ({
  useSkipMarker: useSkipMarkerMock,
}));

describe("SkipMarkerPill", () => {
  afterEach(() => {
    useSkipMarkerMock.mockReset();
  });

  it("renders the intro label with the countdown and skips on click", () => {
    const onSkip = vi.fn();
    useSkipMarkerMock.mockReturnValue({ visible: true, kind: "intro", countdown: 3, onSkip });
    render(<SkipMarkerPill />);

    const pill = screen.getByRole("button", { name: "Skip intro" });
    expect(pill).toHaveTextContent(strings.player.skipIntro(3));
    fireEvent.click(pill);
    expect(onSkip).toHaveBeenCalledTimes(1);
  });

  it("renders the credits label for the credits marker", () => {
    useSkipMarkerMock.mockReturnValue({ visible: true, kind: "credits", countdown: 4, onSkip: vi.fn() });
    render(<SkipMarkerPill />);
    expect(screen.getByRole("button", { name: "Skip credits" })).toHaveTextContent(
      strings.player.skipCredits(4),
    );
  });

  it("renders the heads-up label in the T-30 showcase (no countdown)", () => {
    useSkipMarkerMock.mockReturnValue({ visible: true, kind: "credits", countdown: 5, showcase: true, onSkip: vi.fn() });
    render(<SkipMarkerPill />);
    const pill = screen.getByRole("button", { name: "Skip credits" });
    expect(pill).toHaveTextContent(strings.player.skipCreditsHeadsUp);
    expect(pill).not.toHaveTextContent("·"); // no countdown suffix
  });

  it("renders nothing when hidden", () => {
    useSkipMarkerMock.mockReturnValue({ visible: false, kind: null, countdown: 5, onSkip: vi.fn() });
    const { container } = render(<SkipMarkerPill />);
    expect(container.firstChild).toBeNull();
  });
});
