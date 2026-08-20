import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { SkipIntroPill } from "@/features/player/components/SkipIntroPill";
import { strings } from "@/lib/strings";

describe("SkipIntroPill", () => {
  it("renders the skip-intro button when visible", () => {
    render(<SkipIntroPill visible onSkip={vi.fn()} />);

    expect(screen.getByRole("button", { name: strings.player.skipIntro })).toBeInTheDocument();
  });

  it("renders nothing when hidden", () => {
    render(<SkipIntroPill visible={false} onSkip={vi.fn()} />);

    expect(screen.queryByRole("button", { name: strings.player.skipIntro })).not.toBeInTheDocument();
  });
});
