import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { CollectionCard } from "@/components/collections/collection-card";

describe("CollectionCard", () => {
  it("renders name, count, and type", () => {
    render(<CollectionCard name="Sci-Fi Favorites" itemCount={5} type="manual" onClick={vi.fn()} />);
    expect(screen.getByText("Sci-Fi Favorites")).toBeInTheDocument();
    expect(screen.getByText("5 items")).toBeInTheDocument();
    expect(screen.getByText("Manual")).toBeInTheDocument();
  });
});
