import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/dropdown-menu";

describe("DropdownMenuItem", () => {
  it("renders a disabled item with correct attributes and no-op click", () => {
    const onSelect = vi.fn();
    render(
      <DropdownMenu label="Test menu" trigger={<span>Open</span>}>
        <DropdownMenuItem onSelect={onSelect} disabled>
          Disabled action
        </DropdownMenuItem>
      </DropdownMenu>,
    );

    // Open the menu first
    fireEvent.click(screen.getByRole("button", { name: "Test menu" }));

    const item = screen.getByRole("menuitem", { name: "Disabled action" });
    expect(item).toBeDisabled();
    expect(item).toHaveAttribute("aria-disabled", "true");
    expect(item.className).toContain("cursor-not-allowed");
    expect(item.className).toContain("opacity-50");

    fireEvent.click(item);
    expect(onSelect).not.toHaveBeenCalled();
  });

  it("renders an enabled item that fires onSelect on click", () => {
    const onSelect = vi.fn();
    render(
      <DropdownMenu label="Test menu" trigger={<span>Open</span>}>
        <DropdownMenuItem onSelect={onSelect}>Enabled action</DropdownMenuItem>
      </DropdownMenu>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Test menu" }));

    const item = screen.getByRole("menuitem", { name: "Enabled action" });
    expect(item).not.toBeDisabled();

    fireEvent.click(item);
    expect(onSelect).toHaveBeenCalledOnce();
  });
});
