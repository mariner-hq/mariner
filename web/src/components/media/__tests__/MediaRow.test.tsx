import { describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import { renderWithProvider } from "@/test/render-page";
import { MediaRow } from "@/components/media/MediaRow";
import { mockItems } from "@/lib/mock";

describe("MediaRow", () => {
  it("renders the row title and its items", () => {
    renderWithProvider(<MediaRow title="Continue watching" items={mockItems.slice(0, 2)} onSelect={vi.fn()} />);
    expect(screen.getByText("Continue watching")).toBeInTheDocument();
    // Each title appears twice: the hover overlay and the meta line below.
    expect(screen.getAllByText("The Silent Void")).toHaveLength(2);
    expect(screen.getAllByText("Submerged Geometry")).toHaveLength(2);
  });

  it("renders wide continue-watching cards with progress in the wide variant", () => {
    renderWithProvider(
      <MediaRow
        variant="wide"
        title="Continue watching"
        items={mockItems.slice(0, 2)}
        progress={{ [mockItems[0].id]: 0.5 }}
        onSelect={vi.fn()}
      />,
    );

    expect(screen.getByRole("progressbar")).toBeInTheDocument();
    expect(screen.getByText("59m left")).toBeInTheDocument();
  });
});
