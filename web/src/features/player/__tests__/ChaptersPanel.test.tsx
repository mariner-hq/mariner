import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { ChaptersPanel } from "@/features/player/components/ChaptersPanel";
import { strings } from "@/lib/strings";

describe("ChaptersPanel", () => {
  it("renders the chapter list with its heading", () => {
    render(
      <ChaptersPanel
        open
        onClose={vi.fn()}
        chapters={[
          { id: "ch-1", title: "Cold Start", time: 0 },
          { id: "ch-2", title: "Ganymede Approach", time: 1_034 },
        ]}
        previewSeed="example_title-s3e4"
        activeChapterId="ch-1"
        onSelect={vi.fn()}
      />,
    );

    expect(screen.getByRole("heading", { name: strings.player.chapters })).toBeInTheDocument();
    expect(screen.getByText("Ganymede Approach")).toBeInTheDocument();
  });
});
