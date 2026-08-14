import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { FeaturedCard } from "@/components/media/featured-card";
import { mockItems } from "@/lib/mock";

describe("FeaturedCard", () => {
  it("renders the eyebrow, title, and meta", () => {
    render(<FeaturedCard item={mockItems[0]} eyebrow="Science Fiction" meta="2023 · 118m" />);

    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByText("Science Fiction")).toBeInTheDocument();
    expect(screen.getByText("2023 · 118m")).toBeInTheDocument();
  });

  it("navigates to detail from the whole-card button", () => {
    const onClick = vi.fn();
    render(<FeaturedCard item={mockItems[0]} onClick={onClick} />);

    screen.getByRole("button", { name: "Open The Silent Void details" }).click();
    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it("fires the play handler from the hover overlay", () => {
    const onPlay = vi.fn();
    render(<FeaturedCard item={mockItems[0]} onPlay={onPlay} />);

    screen.getByRole("button", { name: /Play/ }).click();
    expect(onPlay).toHaveBeenCalledTimes(1);
  });
});
