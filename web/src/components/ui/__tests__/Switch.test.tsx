import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { Switch } from "@/components/ui/Switch";

describe("Switch", () => {
  it("toggles on click", () => {
    const onChange = vi.fn();
    render(<Switch checked={false} onCheckedChange={onChange} label="Autoplay" />);
    fireEvent.click(screen.getByRole("switch", { name: "Autoplay" }));
    expect(onChange).toHaveBeenCalledWith(true);
  });
});
