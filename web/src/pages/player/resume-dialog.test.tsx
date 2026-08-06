import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { ResumeDialog } from "@/pages/player/resume-dialog";
import { strings } from "@/lib/strings";

describe("ResumeDialog", () => {
  it("renders the resume prompt with its title and body", () => {
    render(<ResumeDialog open onOpenChange={vi.fn()} resumeAt={754} onResume={vi.fn()} onRestart={vi.fn()} />);

    expect(screen.getByRole("heading", { name: strings.player.resumeTitle })).toBeInTheDocument();
    expect(screen.getByText(strings.player.resumeBody)).toBeInTheDocument();
  });
});
