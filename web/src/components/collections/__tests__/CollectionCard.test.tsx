import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { CollectionCard } from "@/components/collections/CollectionCard";
import { strings } from "@/lib/strings";

describe("CollectionCard", () => {
  it("renders name and count for a collection", () => {
    render(<CollectionCard name="Sci-Fi Favorites" itemCount={5} kind="collection" onClick={vi.fn()} />);
    expect(screen.getByText("Sci-Fi Favorites")).toBeInTheDocument();
    expect(screen.getByText(strings.collections.items(5))).toBeInTheDocument();
  });

  it("shows the smart badge without a count for a playlist", () => {
    render(<CollectionCard name="Weekend Sci-Fi" kind="smart" onClick={vi.fn()} />);
    expect(screen.getByText("Weekend Sci-Fi")).toBeInTheDocument();
    expect(screen.getByText(strings.collections.smart)).toBeInTheDocument();
    expect(screen.queryByText(strings.collections.items(0))).not.toBeInTheDocument();
  });
});
