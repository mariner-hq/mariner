import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { Tabs } from "@/components/ui/tabs";

describe("Tabs", () => {
  it("marks the active tab", () => {
    render(<Tabs tabs={[{ id: "a", label: "A" }, { id: "b", label: "B" }]} value="a" onValueChange={() => {}} />);
    expect(screen.getByRole("tab", { name: "A" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "B" })).toHaveAttribute("aria-selected", "false");
  });

  it("fires onValueChange when a tab is clicked", () => {
    const onChange = vi.fn();
    render(<Tabs tabs={[{ id: "a", label: "A" }, { id: "b", label: "B" }]} value="a" onValueChange={onChange} />);
    fireEvent.click(screen.getByRole("tab", { name: "B" }));
    expect(onChange).toHaveBeenCalledWith("b");
  });
});
