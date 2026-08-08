import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { ItemActionMenu } from "@/components/media/item-action-menu";
import { mockItems } from "@/lib/mock";

describe("ItemActionMenu", () => {
  it("renders the standard actions", () => {
    render(<ItemActionMenu item={mockItems[0]} onPlay={vi.fn()} onDownload={vi.fn()} onShare={vi.fn()} />);
    expect(screen.getByText("Play")).toBeInTheDocument();
    expect(screen.getByText("Download")).toBeInTheDocument();
    expect(screen.getByText("Share")).toBeInTheDocument();
  });
});
