import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { MissingArtwork } from "@/components/media/missing-artwork";

describe("MissingArtwork", () => {
  it("renders the Mariner mark centered in the empty-state frame", () => {
    const { container } = render(<MissingArtwork className="aspect-[2/3] w-full" />);

    // No <img> — the brand mark is the artwork here.
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    // The mark renders as an inline SVG inside the frame.
    expect(container.querySelector("svg")).toBeInTheDocument();
  });

  it("is decorative and hidden from the a11y tree", () => {
    const { container } = render(<MissingArtwork />);

    expect(container.querySelector("[aria-hidden='true']")).toBeInTheDocument();
  });
});
