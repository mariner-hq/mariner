import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { ArtImage } from "@/components/ui/art-image";

describe("ArtImage", () => {
  it("renders an image with lazy decoding for a valid src", () => {
    render(<ArtImage src="https://example.com/poster.jpg" alt="Poster" />);
    const img = screen.getByRole("img", { name: "Poster" });
    expect(img).toHaveAttribute("loading", "lazy");
    expect(img).toHaveAttribute("decoding", "async");
  });

  it("honors loading=\"eager\" for above-the-fold heroes", () => {
    render(<ArtImage src="https://example.com/hero.jpg" alt="Hero" loading="eager" />);
    expect(screen.getByRole("img", { name: "Hero" })).toHaveAttribute("loading", "eager");
  });

  it("renders the fallback instead of an img when src is missing", () => {
    render(<ArtImage src={null} alt="Poster" />);
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
  });

  it("swaps to the fallback when the image fails to load", () => {
    render(<ArtImage src="https://example.com/broken.jpg" alt="Poster" fallback={<span>No art</span>} />);
    fireEvent.error(screen.getByRole("img"));

    expect(screen.getByText("No art")).toBeInTheDocument();
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
  });
});
