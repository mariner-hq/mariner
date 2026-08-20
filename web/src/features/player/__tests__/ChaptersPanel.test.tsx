import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { ChaptersPanel } from "@/features/player/components/ChaptersPanel";
import { mockPlayer } from "@/lib/mock";
import { strings } from "@/lib/strings";

describe("ChaptersPanel", () => {
  it("renders the chapter list with its heading", () => {
    render(
      <ChaptersPanel
        open
        onClose={vi.fn()}
        chapters={mockPlayer.chapters}
        previewSeed={mockPlayer.backdropSeed}
        activeChapterId="ch-1"
        onSelect={vi.fn()}
      />,
    );

    expect(screen.getByRole("heading", { name: strings.player.chapters })).toBeInTheDocument();
    expect(screen.getByText("Ganymede Approach")).toBeInTheDocument();
  });
});
