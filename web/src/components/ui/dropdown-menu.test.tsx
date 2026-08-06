import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/dropdown-menu";

describe("DropdownMenu", () => {
  it("opens on trigger click and shows items", () => {
    render(
      <DropdownMenu label="More" trigger={<span>⋯</span>}>
        <DropdownMenuItem onSelect={vi.fn()}>Play</DropdownMenuItem>
      </DropdownMenu>,
    );
    expect(screen.queryByText("Play")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "More" }));
    expect(screen.getByText("Play")).toBeInTheDocument();
  });
});
