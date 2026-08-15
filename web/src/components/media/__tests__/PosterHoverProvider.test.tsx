import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { PosterHoverProvider, usePosterPin, useSetPosterHover } from "@/components/media/PosterHoverProvider";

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

    // The failed src re-mounts onto the transparent pixel (keyed by src).
    const replacement = container.querySelector("[aria-hidden='true'] img");
    expect(replacement?.getAttribute("src")).not.toBe("https://example.com/broken.jpg");
  });

  it("pins the ambient layer and ignores hovers while pinned (detail pages)", () => {
    function Consumer() {
      const setHoveredSrc = useSetPosterHover();
      const pin = usePosterPin();
      return (
        <>
          <button type="button" onMouseEnter={() => setHoveredSrc("https://example.com/hover.jpg")}>
            hover me
          </button>
          <button type="button" onClick={() => pin("https://example.com/pinned.jpg")}>
            pin me
          </button>
        </>
      );
    }

    const { container } = render(
      <PosterHoverProvider>
        <Consumer />
      </PosterHoverProvider>,
    );

    fireEvent.click(screen.getByText("pin me"));
    const img = container.querySelector("[aria-hidden='true'] img");
    expect(img?.getAttribute("src")).toBe("https://example.com/pinned.jpg");

    // A hover after pinning must not override the pinned backdrop. Re-query
    // the DOM here: the ambient img is keyed by src, so a pin regression that
    // lets the hover repaint would remount it and the node captured above
    // would keep reporting the pinned src forever.
    fireEvent.mouseEnter(screen.getByText("hover me"));
    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).toBe(
      "https://example.com/pinned.jpg",
    );
  });
});
