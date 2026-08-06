import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { SeekBar } from "@/pages/player/seek-bar";
import { strings } from "@/lib/strings";

describe("SeekBar", () => {
  it("renders a slider exposing the current position", () => {
    render(<SeekBar duration={2_590} position={754} buffered={1_000} previewSeed="example_title-s3e4" onSeek={vi.fn()} />);

    expect(screen.getByRole("slider", { name: strings.player.seek })).toHaveAttribute("aria-valuenow", "754");
  });
});
