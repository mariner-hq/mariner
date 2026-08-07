import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { Tabs } from "@/components/ui/tabs";

const TABS = [
  { id: "a", label: "A" },
  { id: "b", label: "B" },
];

describe("Tabs", () => {
  it("marks the active tab", () => {
    render(<Tabs tabs={TABS} value="a" onValueChange={() => {}} />);
    expect(screen.getByRole("tab", { name: "A" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "B" })).toHaveAttribute("aria-selected", "false");
  });

  it("fires onValueChange when a tab is clicked", () => {
    const onChange = vi.fn();
    render(<Tabs tabs={TABS} value="a" onValueChange={onChange} />);
    fireEvent.click(screen.getByRole("tab", { name: "B" }));
    expect(onChange).toHaveBeenCalledWith("b");
  });

  it("moves selection and focus with arrow keys (roving tabindex)", () => {
    const onChange = vi.fn();
    render(<Tabs tabs={TABS} value="a" onValueChange={onChange} />);
    const tabA = screen.getByRole("tab", { name: "A" });
    const tabB = screen.getByRole("tab", { name: "B" });

    fireEvent.keyDown(tabA, { key: "ArrowRight" });
    expect(onChange).toHaveBeenCalledWith("b");
    expect(document.activeElement).toBe(tabB);

    fireEvent.keyDown(tabB, { key: "Home" });
    expect(onChange).toHaveBeenCalledWith("a");
    expect(document.activeElement).toBe(tabA);
  });
});
