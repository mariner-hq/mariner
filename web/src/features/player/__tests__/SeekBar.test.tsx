import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { SeekBar } from "@/features/player/components/SeekBar";
import { strings } from "@/lib/strings";
import type { TrickplayManifest } from "@/features/player/lib/trickplay";

const trickplay: TrickplayManifest = {
  sprite_url: "/api/v1/items/item-1/trickplay/sprite.jpg",
  thumb_width: 320,
  thumb_height: 180,
  tile_columns: 2,
  tile_rows: 1,
  interval_seconds: 10,
  frame_count: 2,
  frames: [
    { t: 0, x: 0, y: 0 },
    { t: 10, x: 320, y: 0 },
  ],
};

describe("SeekBar", () => {
  it("renders a slider exposing the current position", () => {
    render(<SeekBar duration={2_590} position={754} buffered={1_000} sessionStart={0} trickplay={trickplay} onSeek={vi.fn()} />);

    expect(screen.getByRole("slider", { name: strings.player.seek })).toHaveAttribute("aria-valuenow", "754");
  });

  it("shows a trickplay frame preview while scrubbing", () => {
    render(<SeekBar duration={100} position={0} buffered={50} sessionStart={0} trickplay={trickplay} onSeek={vi.fn()} />);

    const slider = screen.getByRole("slider", { name: strings.player.seek });
    // jsdom reports a zero-size rect — pin the geometry the ratio needs.
    vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({ left: 0, width: 100 } as DOMRect);
    fireEvent.pointerMove(slider, { clientX: 40, pointerId: 1 });

    // The preview shows the sprite tile for the hovered second, plus the time.
    expect(screen.getByText("00:40")).toBeInTheDocument();
    // The sprite is driven through custom properties (cssVars, ADR-050) — the
    // preview element carries the sprite URL in --sprite-url, not inline styles.
    const preview = screen.getByText("00:40").parentElement?.querySelector("[style*='--sprite-url']");
    expect(preview).not.toBeNull();
  });

  it("shows only the timestamp when trickplay is unavailable", () => {
    render(<SeekBar duration={100} position={0} buffered={50} sessionStart={0} trickplay={null} onSeek={vi.fn()} />);

    const slider = screen.getByRole("slider", { name: strings.player.seek });
    vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({ left: 0, width: 100 } as DOMRect);
    fireEvent.pointerMove(slider, { clientX: 40, pointerId: 1 });

    expect(screen.getByText("00:40")).toBeInTheDocument();
    expect(document.querySelector("[style*='--sprite-url']")).toBeNull();
  });

  it("seeks via drag-and-release", () => {
    const onSeek = vi.fn();
    render(<SeekBar duration={100} position={0} buffered={50} sessionStart={0} trickplay={null} onSeek={onSeek} />);

    const slider = screen.getByRole("slider", { name: strings.player.seek });
    vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({ left: 0, width: 100 } as DOMRect);

    // Pointer down + move + up = one drag gesture; the seek commits on release.
    fireEvent.pointerDown(slider, { clientX: 50, pointerId: 1 });
    fireEvent.pointerMove(slider, { clientX: 80, pointerId: 1 });
    expect(onSeek).not.toHaveBeenCalled();
    fireEvent.pointerUp(slider, { clientX: 80, pointerId: 1 });

    expect(onSeek).toHaveBeenCalledTimes(1);
    expect(onSeek).toHaveBeenCalledWith(80);
  });

  it("starts the buffered fill at the session start", () => {
    render(<SeekBar duration={100} position={50} buffered={70} sessionStart={40} trickplay={null} onSeek={vi.fn()} />);

    // The buffered region is [40, 70] in content time — its fill must be
    // offset from the left edge, not cover [0, 70].
    const bufferedFill = document.querySelector("[style*='--fill-left']");
    expect(bufferedFill).not.toBeNull();
    expect((bufferedFill as HTMLElement).style.getPropertyValue("--fill-left")).toBe("40%");
    expect((bufferedFill as HTMLElement).style.getPropertyValue("--fill-width")).toBe("30%");
  });

  it("renders the progress fill and thumb with the layout utilities", () => {
    render(<SeekBar duration={100} position={25} buffered={70} sessionStart={0} trickplay={null} onSeek={vi.fn()} />);

    // The fill/thumb sizes come from the .w-fill/.l-fill utilities consuming
    // the --fill custom property — without them the bar renders empty (the
    // regression that made the progress invisible).
    expect(document.querySelector(".w-fill.bg-accent-sea-glass")).not.toBeNull();
    expect(document.querySelector(".l-fill.rounded-full.bg-accent-sea-glass")).not.toBeNull();
  });

  it("anchors the hover preview at the pointer instead of the left edge", () => {
    render(<SeekBar duration={100} position={0} buffered={50} sessionStart={0} trickplay={null} onSeek={vi.fn()} />);

    const slider = screen.getByRole("slider", { name: strings.player.seek });
    vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({ left: 0, width: 100 } as DOMRect);
    fireEvent.pointerMove(slider, { clientX: 40, pointerId: 1 });

    // The preview carries .l-fill (left: var(--fill)) — without it the box
    // rendered pinned to the absolute left edge while the dot moved correctly.
    const preview = screen.getByText("00:40").parentElement;
    expect(preview?.className).toContain("l-fill");
    expect((preview as HTMLElement).style.getPropertyValue("--fill")).toBe("40%");
  });

  it("keeps the thumb on the playhead while hovering (only the preview follows)", () => {
    render(<SeekBar duration={100} position={25} buffered={50} sessionStart={0} trickplay={null} onSeek={vi.fn()} />);

    const slider = screen.getByRole("slider", { name: strings.player.seek });
    vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({ left: 0, width: 100 } as DOMRect);
    fireEvent.pointerMove(slider, { clientX: 90, pointerId: 1 });

    // The preview box shows the hovered second…
    expect(screen.getByText("01:30")).toBeInTheDocument();
    // …but the thumb stays at the real playhead (25%) — hover never moves it.
    const thumb = document.querySelector(".l-fill.rounded-full.bg-accent-sea-glass") as HTMLElement;
    expect(thumb.style.getPropertyValue("--fill")).toBe("25%");
  });

  it("is inert while a remux is still growing (WI-5 v2)", () => {
    const onSeek = vi.fn();
    render(
      <SeekBar duration={100} position={0} buffered={50} sessionStart={0} disabled trickplay={null} onSeek={onSeek} />,
    );

    const slider = screen.getByRole("slider", { name: strings.player.seek });
    vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({ left: 0, width: 100 } as DOMRect);

    // Drag + release must not seek; keyboard must not seek either.
    fireEvent.pointerDown(slider, { clientX: 50, pointerId: 1 });
    fireEvent.pointerMove(slider, { clientX: 80, pointerId: 1 });
    fireEvent.pointerUp(slider, { clientX: 80, pointerId: 1 });
    fireEvent.keyDown(slider, { key: "ArrowRight" });
    expect(onSeek).not.toHaveBeenCalled();
    // Exposed as inert: removed from the tab order + announced as disabled.
    expect(slider).toHaveAttribute("aria-disabled", "true");
    expect(slider).toHaveAttribute("tabindex", "-1");
  });
});
