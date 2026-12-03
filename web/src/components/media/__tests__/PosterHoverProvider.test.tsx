import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import {
  PosterHoverProvider,
  usePosterDefault,
  usePosterPin,
  useSetPosterHover,
} from "@/components/media/PosterHoverProvider";

describe("PosterHoverProvider", () => {
  it("renders children and the decorative ambient layer", () => {
    const { container } = render(
      <PosterHoverProvider>
        <p>content</p>
      </PosterHoverProvider>,
    );

    expect(screen.getByText("content")).toBeInTheDocument();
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

    // A hover after pinning must not override the pinned backdrop. Re-query the DOM:
    // the ambient img is keyed by src, so a repaint remounts it and a stale node would hide the regression.
    fireEvent.mouseEnter(screen.getByText("hover me"));
    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).toBe(
      "https://example.com/pinned.jpg",
    );
  });

  it("falls back to the page's default poster and lets hovers override it", () => {
    function Probe() {
      usePosterDefault("https://default.jpg");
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
        <Probe />
      </PosterHoverProvider>,
    );

    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).toBe("https://default.jpg");

    const hoverMe = screen.getByText("hover me");
    fireEvent.mouseEnter(hoverMe);
    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).toBe(
      "https://example.com/poster.jpg",
    );

    fireEvent.mouseLeave(hoverMe);
    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).toBe("https://default.jpg");
  });

  it("ignores the registered default while a poster is pinned", () => {
    function Probe() {
      usePosterDefault("https://default.jpg");
      const pin = usePosterPin();
      return (
        <button type="button" onClick={() => pin("https://example.com/pinned.jpg")}>
          pin me
        </button>
      );
    }

    const { container } = render(
      <PosterHoverProvider>
        <Probe />
      </PosterHoverProvider>,
    );

    fireEvent.click(screen.getByText("pin me"));
    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).toBe(
      "https://example.com/pinned.jpg",
    );
  });

  it("keeps the last registered default when a page has no art (null is a no-op)", () => {
    function WithArt() {
      usePosterDefault("https://first.jpg");
      return <p>first page</p>;
    }
    function EmptyPage() {
      usePosterDefault(null);
      return <p>empty page</p>;
    }

    const { container, rerender } = render(
      <PosterHoverProvider>
        <WithArt />
      </PosterHoverProvider>,
    );
    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).toBe(
      "https://first.jpg",
    );

    // Navigating to the empty page must not yank the wash away.
    rerender(
      <PosterHoverProvider>
        <EmptyPage />
      </PosterHoverProvider>,
    );
    expect(container.querySelector("[aria-hidden='true'] img")?.getAttribute("src")).toBe(
      "https://first.jpg",
    );
  });

  it("is a no-op outside the provider (no ambient layer to project onto)", () => {
    function Standalone() {
      usePosterDefault("https://default.jpg");
      return <p>standalone</p>;
    }

    render(<Standalone />);
    expect(screen.getByText("standalone")).toBeInTheDocument();
  });
});
