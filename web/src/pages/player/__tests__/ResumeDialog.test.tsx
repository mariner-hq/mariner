import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { ResumeDialog } from "@/pages/player/ResumeDialog";
import { strings } from "@/lib/strings";

describe("ResumeDialog", () => {
  it("renders the resume prompt with its title and body", () => {
    render(<ResumeDialog open onOpenChange={vi.fn()} resumeAt={754} onResume={vi.fn()} onRestart={vi.fn()} />);

    expect(screen.getByRole("heading", { name: strings.player.resumeTitle })).toBeInTheDocument();
    expect(screen.getByText(strings.player.resumeBody)).toBeInTheDocument();
  });

  it("opts back into pointer events so the player's pointer-transparent shell can't swallow its buttons", () => {
    // The dialog renders inside PlayerShell, whose root is pointer-events-none
    // (clicks on the video area toggle play/pause). A modal that doesn't set
    // pointer-events-auto inherits `none` and becomes unclickable in the real
    // browser — jsdom doesn't hit-test, so only a class assertion catches this.
    render(<ResumeDialog open onOpenChange={vi.fn()} resumeAt={754} onResume={vi.fn()} onRestart={vi.fn()} />);

    expect(screen.getByRole("dialog").className).toContain("pointer-events-auto");
  });
});
