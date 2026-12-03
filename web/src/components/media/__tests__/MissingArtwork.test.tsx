import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { MissingArtwork } from "@/components/media/MissingArtwork";

describe("MissingArtwork", () => {
  it("renders the Mariner mark centered in the empty-state frame", () => {
    const { container } = render(<MissingArtwork className="aspect-[2/3] w-full" />);

    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    expect(container.querySelector("svg")).toBeInTheDocument();
  });

  it("is decorative and hidden from the a11y tree", () => {
    const { container } = render(<MissingArtwork />);

    expect(container.querySelector("[aria-hidden='true']")).toBeInTheDocument();
  });
});
