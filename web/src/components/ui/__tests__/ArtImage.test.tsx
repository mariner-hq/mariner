import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { ArtImage } from "@/components/ui/ArtImage";

describe("ArtImage", () => {
  it.each(["items/a/images/poster", "shows/b/images/backdrop", "seasons/c/images/poster", "people/d/images/headshot"])(
    "tries a thumbnail once before the original and fallback: %s", (path) => {
      const src = `/api/v1/${path}`;
      render(<ArtImage thumbnail src={src} alt="Art" />);
      const img = screen.getByRole("img");
      expect(img).toHaveAttribute("src", `${src}?size=thumb`);
      fireEvent.error(img);
      expect(img).toHaveAttribute("src", src);
      fireEvent.error(img);
      expect(screen.queryByRole("img")).not.toBeInTheDocument();
    },
  );

  it.each(["/api/v1/share/token/items/a/images/poster", "/api/v1/items/a/images/variant/1",
    "/api/v1/items/a/images/poster?v=2", "https://example.com/api/v1/items/a/images/poster"])(
    "leaves other artwork URLs intact: %s", (src) => {
      render(<ArtImage thumbnail src={src} alt="Art" />);
      expect(screen.getByRole("img")).toHaveAttribute("src", src);
    },
  );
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
