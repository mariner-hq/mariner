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

  it("renders the static intro label and skips on click", () => {
    const onSkip = vi.fn();
    useSkipMarkerMock.mockReturnValue({ visible: true, kind: "intro", onSkip });
    render(<SkipMarkerPill />);

    const pill = screen.getByRole("button", { name: strings.player.skipIntro });
    expect(pill).toHaveTextContent(strings.player.skipIntro);
    expect(pill).not.toHaveTextContent("·"); // no countdown suffix — the pill persists
    fireEvent.click(pill);
    expect(onSkip).toHaveBeenCalledTimes(1);
  });

  it("renders the static credits label for the credits marker", () => {
    useSkipMarkerMock.mockReturnValue({ visible: true, kind: "credits", onSkip: vi.fn() });
    render(<SkipMarkerPill />);
    expect(screen.getByRole("button", { name: strings.player.skipCredits })).toHaveTextContent(
      strings.player.skipCredits,
    );
  });

  it("renders nothing when no marker is eligible", () => {
    useSkipMarkerMock.mockReturnValue({ visible: false, kind: null, onSkip: vi.fn() });
    const { container } = render(<SkipMarkerPill />);
    expect(container.firstChild).toBeNull();
  });
});
