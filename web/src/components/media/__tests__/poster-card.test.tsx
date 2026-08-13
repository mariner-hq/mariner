import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { PosterCard } from "@/components/media/poster-card";
import { mockItems } from "@/lib/mock";

describe("PosterCard", () => {
  it("renders the title and year meta", () => {
    render(<PosterCard item={mockItems[0]} />);

    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByText("2023")).toBeInTheDocument();
  });

  it("renders a Mariner-mark placeholder when the item has no artwork", () => {
    const item = { ...mockItems[0], poster_url: null };
    const { container } = render(<PosterCard item={item} />);

    // No <img> when there is no art — the placeholder frame renders instead.
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    expect(container.querySelector("svg")).toBeInTheDocument();
    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
  });

  it("fires the click handler when the art button is activated", () => {
    const onSelect = vi.fn();
    render(<PosterCard item={mockItems[0]} onClick={onSelect} />);

    // The whole-card button navigates to detail — its name says so, unlike
    // the hover play button which actually starts playback.
    screen.getByRole("button", { name: "Open The Silent Void details" }).click();
    expect(onSelect).toHaveBeenCalledTimes(1);
  });
});
