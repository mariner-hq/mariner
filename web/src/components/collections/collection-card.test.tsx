import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { CollectionCard } from "@/components/collections/collection-card";
import { mockCollections } from "@/lib/mock";

describe("CollectionCard", () => {
  it("renders name, count, and type", () => {
    render(<CollectionCard collection={mockCollections[0]} onClick={vi.fn()} />);
    expect(screen.getByText("Sci-Fi Favorites")).toBeInTheDocument();
    expect(screen.getByText("5 items")).toBeInTheDocument();
    expect(screen.getByText("Manual")).toBeInTheDocument();
  });
});
