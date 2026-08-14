import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { ContinueWatchingCard } from "@/components/media/continue-watching-card";
import { mockItems } from "@/lib/mock";

describe("ContinueWatchingCard", () => {
  it("renders the title and year when nothing is in progress", () => {
    render(<ContinueWatchingCard item={mockItems[0]} />);

    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByText("2023")).toBeInTheDocument();
  });

  it("renders the progress bar and time-remaining meta while in progress", () => {
    render(<ContinueWatchingCard item={mockItems[0]} progress={0.9} />);

    expect(screen.getByRole("progressbar")).toBeInTheDocument();
    expect(screen.getByText("12m left")).toBeInTheDocument();
  });

  it("fires the play handler from the hover overlay", () => {
    const onPlay = vi.fn();
    render(<ContinueWatchingCard item={mockItems[0]} progress={0.5} onPlay={onPlay} />);

    screen.getByRole("button", { name: /Play/ }).click();
    expect(onPlay).toHaveBeenCalledTimes(1);
  });
});
