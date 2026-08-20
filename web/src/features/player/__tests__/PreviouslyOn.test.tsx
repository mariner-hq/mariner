import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { PreviouslyOn } from "@/features/player/components/PreviouslyOn";
import { strings } from "@/lib/strings";

describe("PreviouslyOn", () => {
  it("renders the recap overlay with its label and title", () => {
    render(<PreviouslyOn title="Example Title" bullets={["Holden struggles with the protomolecule."]} onPlay={vi.fn()} onSkip={vi.fn()} />);

    expect(screen.getByText(strings.player.previouslyOn)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Example Title" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.player.recapPlay })).toBeInTheDocument();
  });
});
