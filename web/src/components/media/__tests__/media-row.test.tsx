import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { MediaRow } from "@/components/media/media-row";
import { mockItems } from "@/lib/mock";

describe("MediaRow", () => {
  it("renders the row title and its items", () => {
    render(<MediaRow title="Continue watching" items={mockItems.slice(0, 2)} onSelect={vi.fn()} />);
    expect(screen.getByText("Continue watching")).toBeInTheDocument();
    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByText("Submerged Geometry")).toBeInTheDocument();
  });

  it("renders wide continue-watching cards with progress in the wide variant", () => {
    render(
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
