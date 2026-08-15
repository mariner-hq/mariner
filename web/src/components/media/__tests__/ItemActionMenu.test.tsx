import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { ItemActionMenu } from "@/components/media/ItemActionMenu";
import { mockItems } from "@/lib/mock";
import { strings } from "@/lib/strings";

describe("ItemActionMenu", () => {
  it("renders the standard actions", () => {
    render(<ItemActionMenu item={mockItems[0]} onPlay={vi.fn()} onDownload={vi.fn()} onShare={vi.fn()} />);
    expect(screen.getByText("Play")).toBeInTheDocument();
    expect(screen.getByText("Download")).toBeInTheDocument();
    expect(screen.getByText("Share")).toBeInTheDocument();
  });

  it("renders the add-to-collection action", () => {
    render(<ItemActionMenu item={mockItems[0]} onAddToCollection={vi.fn()} />);
    expect(screen.getByText(strings.collections.addToCollection)).toBeInTheDocument();
  });
});
