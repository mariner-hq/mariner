import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { Slider } from "@/components/ui/Slider";

describe("Slider", () => {
  it("reports value changes", () => {
    const onValueChange = vi.fn();
    render(<Slider value={30} onValueChange={onValueChange} label="Volume" />);

    const slider = screen.getByRole("slider", { name: "Volume" });
    expect(slider).toHaveValue("30");
    fireEvent.change(slider, { target: { value: "55" } });
    expect(onValueChange).toHaveBeenCalledWith(55);
  });
});
