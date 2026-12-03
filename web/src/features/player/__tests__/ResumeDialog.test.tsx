import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { ResumeDialog } from "@/features/player/components/ResumeDialog";
import { strings } from "@/lib/strings";

describe("ResumeDialog", () => {
  it("renders the resume prompt with its title and body", () => {
    render(<ResumeDialog open onOpenChange={vi.fn()} resumeAt={754} onResume={vi.fn()} onRestart={vi.fn()} />);

    expect(screen.getByRole("heading", { name: strings.player.resumeTitle })).toBeInTheDocument();
    expect(screen.getByText(strings.player.resumeBody)).toBeInTheDocument();
  });

  it("keeps its buttons interactive inside the pointer-transparent player shell", () => {
    // The dialog renders inside PlayerShell (pointer-events-none root) and opts
    // back in so its buttons stay clickable; jsdom can't hit-test, so assert the
    // handlers fire.
    const onResume = vi.fn();
    const onRestart = vi.fn();
    render(
      <ResumeDialog open onOpenChange={vi.fn()} resumeAt={754} onResume={onResume} onRestart={onRestart} />,
    );

    fireEvent.click(screen.getByRole("button", { name: strings.player.resumeFrom("12:34") }));
    expect(onResume).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: strings.player.restart }));
    expect(onRestart).toHaveBeenCalledTimes(1);
  });
});
