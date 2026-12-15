import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { useHomeDirectionalFocus } from "@/features/home/hooks/use-home-directional-focus";

function Controls({ directional = false }: { directional?: boolean }) {
  const ref = useHomeDirectionalFocus(true);
  return (
    <div data-input={directional ? "directional" : undefined} ref={ref}>
      <button>First</button>
      <button disabled>Disabled</button>
      <button>Across</button>
      <button>Below</button>
    </div>
  );
}

describe("Home directional focus", () => {
  it("leaves desktop arrow scrolling to the browser without measuring controls", () => {
    render(<Controls />);
    const first = screen.getByText("First");
    first.focus();
    const measure = vi.spyOn(first, "getBoundingClientRect");
    expect(fireEvent.keyDown(first, { key: "ArrowDown" })).toBe(true);
    expect(measure).not.toHaveBeenCalled();
    expect(first).toHaveFocus();
  });

  it("moves by visual direction on a directional host, skipping disabled controls and shortcuts", () => {
    render(<Controls directional />);
    const [first, , across, below] = screen.getAllByRole("button");
    for (const [index, control] of screen.getAllByRole("button").entries()) {
      control.scrollIntoView = vi.fn();
      vi.spyOn(control, "getBoundingClientRect").mockReturnValue(
        new DOMRect(index === 3 ? 0 : index * 80, index === 3 ? 80 : 0, 40, 40),
      );
    }
    first.focus();
    expect(fireEvent.keyDown(first, { key: "ArrowRight", altKey: true })).toBe(true);
    expect(fireEvent.keyDown(first, { key: "ArrowRight" })).toBe(false);
    expect(across).toHaveFocus();
    fireEvent.keyDown(across, { key: "ArrowLeft" });
    expect(first).toHaveFocus();
    fireEvent.keyDown(first, { key: "ArrowDown" });
    expect(below).toHaveFocus();
    expect(fireEvent.keyDown(below, { key: "ArrowDown" })).toBe(true);
  });
});
