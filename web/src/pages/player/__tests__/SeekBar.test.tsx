import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { SeekBar } from "@/pages/player/SeekBar";
import { strings } from "@/lib/strings";
import type { TrickplayManifest } from "@/lib/trickplay";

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
    render(<SeekBar duration={2_590} position={754} buffered={1_000} trickplay={trickplay} onSeek={vi.fn()} />);

    expect(screen.getByRole("slider", { name: strings.player.seek })).toHaveAttribute("aria-valuenow", "754");
  });

  it("shows a trickplay frame preview while scrubbing", () => {
    render(<SeekBar duration={100} position={0} buffered={50} trickplay={trickplay} onSeek={vi.fn()} />);

    const slider = screen.getByRole("slider", { name: strings.player.seek });
    // jsdom reports a zero-size rect — pin the geometry the ratio needs.
    vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({ left: 0, width: 100 } as DOMRect);
    fireEvent.mouseMove(slider, { clientX: 40 });

    // The preview shows the sprite tile for the hovered second, plus the time.
    expect(screen.getByText("00:40")).toBeInTheDocument();
    const preview = screen.getByText("00:40").parentElement?.querySelector("[style*='background-image']");
    expect(preview).not.toBeNull();
  });

  it("shows only the timestamp when trickplay is unavailable", () => {
    render(<SeekBar duration={100} position={0} buffered={50} trickplay={null} onSeek={vi.fn()} />);

    const slider = screen.getByRole("slider", { name: strings.player.seek });
    vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({ left: 0, width: 100 } as DOMRect);
    fireEvent.mouseMove(slider, { clientX: 40 });

    expect(screen.getByText("00:40")).toBeInTheDocument();
    expect(document.querySelector("[style*='background-image']")).toBeNull();
  });

  it("seeks via click", () => {
    const onSeek = vi.fn();
    render(<SeekBar duration={100} position={0} buffered={50} trickplay={null} onSeek={onSeek} />);

    fireEvent.click(screen.getByRole("slider", { name: strings.player.seek }), { clientX: 50 });

    expect(onSeek).toHaveBeenCalledWith(expect.any(Number));
  });
});
