import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { PosterHoverProvider, useSetPosterHover } from "@/components/media/poster-hover";

describe("PosterHoverProvider", () => {
  it("renders children and the decorative ambient layer", () => {
    const { container } = render(
      <PosterHoverProvider>
        <p>content</p>
      </PosterHoverProvider>,
    );

    expect(screen.getByText("content")).toBeInTheDocument();
    // The ambient layer is decorative and holds an <img> (transparent while idle).
    expect(container.querySelector("[aria-hidden='true'] img")).not.toBeNull();
  });

  it("projects the hovered poster art onto the ambient layer", () => {
    function Consumer() {
      const setHoveredSrc = useSetPosterHover();
      return (
        <button type="button" onMouseEnter={() => setHoveredSrc("https://example.com/poster.jpg")}>
          hover me
        </button>
      );
    }

    const { container } = render(
      <PosterHoverProvider>
        <Consumer />
      </PosterHoverProvider>,
    );

    fireEvent.mouseEnter(screen.getByText("hover me"));
    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).toBe(
      "https://example.com/poster.jpg",
    );
  });

  it("clears the projected art when the pointer leaves the card", () => {
    function Consumer() {
      const setHoveredSrc = useSetPosterHover();
      return (
        <button
          type="button"
          onMouseEnter={() => setHoveredSrc("https://example.com/poster.jpg")}
          onMouseLeave={() => setHoveredSrc(null)}
        >
          hover me
        </button>
      );
    }

    const { container } = render(
      <PosterHoverProvider>
        <Consumer />
      </PosterHoverProvider>,
    );

    const hoverMe = screen.getByText("hover me");
    fireEvent.mouseEnter(hoverMe);
    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).toBe(
      "https://example.com/poster.jpg",
    );

    fireEvent.mouseLeave(hoverMe);
    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).not.toBe(
      "https://example.com/poster.jpg",
    );
  });

  it("drops to the transparent pixel when the projected art fails to load", () => {
    function Consumer() {
      const setHoveredSrc = useSetPosterHover();
      return (
        <button type="button" onMouseEnter={() => setHoveredSrc("https://example.com/broken.jpg")}>
          hover me
        </button>
      );
    }

    const { container } = render(
      <PosterHoverProvider>
        <Consumer />
      </PosterHoverProvider>,
    );

    fireEvent.mouseEnter(screen.getByText("hover me"));
    const img = container.querySelector("[aria-hidden='true'] img");
    expect(img).not.toBeNull();
    if (img) fireEvent.error(img);

    expect(img?.getAttribute("src")).not.toBe("https://example.com/broken.jpg");
  });
});
