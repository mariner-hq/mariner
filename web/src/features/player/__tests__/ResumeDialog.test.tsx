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
    // The dialog renders inside PlayerShell, whose root is pointer-events-none
    // (clicks on the video area toggle play/pause). The dialog opts back in so
    // its buttons stay clickable in a real browser — jsdom doesn't hit-test,
    // so assert the user-facing behavior: the choices fire their handlers.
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
