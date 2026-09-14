import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { Grid2x2, List } from "lucide-react";
import { ViewToggle, type ViewOption } from "@/components/browse/ViewToggle";

const OPTIONS: readonly ViewOption<"grid" | "list">[] = [
  { value: "grid", label: "Grid View", icon: Grid2x2 },
  { value: "list", label: "List View", icon: List },
];

describe("ViewToggle", () => {
  it("exposes the selection with aria-pressed, not color alone", () => {
    render(<ViewToggle label="View" value="grid" options={OPTIONS} onChange={vi.fn()} />);

    expect(screen.getByRole("group", { name: "View" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Grid View" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "List View" })).toHaveAttribute("aria-pressed", "false");
  });

  it("reports the chosen view", () => {
    const onChange = vi.fn();
    render(<ViewToggle label="View" value="grid" options={OPTIONS} onChange={onChange} />);

    fireEvent.click(screen.getByRole("button", { name: "List View" }));

    expect(onChange).toHaveBeenCalledWith("list");
  });

  it("matches the toolbar's shared control height", () => {
    render(<ViewToggle label="View" value="grid" options={OPTIONS} onChange={vi.fn()} />);

    // 36px box with 28px buttons — the same h-9 the sort menu and filter
    // trigger render at, so the toolbar row does not step.
    expect(screen.getByRole("group", { name: "View" })).toHaveClass("h-9");
    expect(screen.getByRole("button", { name: "Grid View" })).toHaveClass("h-7", "w-7");
  });
});
