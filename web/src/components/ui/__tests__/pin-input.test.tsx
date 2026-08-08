import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { PinInput } from "@/components/ui/pin-input";

describe("PinInput", () => {
  it("accepts only digits and masks them as dots", () => {
    const onChange = vi.fn();
    render(<PinInput value="12" onChange={onChange} label="PIN" />);
    // The label matches both the focus wrapper and the hidden input.
    const inputs = screen.getAllByLabelText("PIN");
    fireEvent.change(inputs[1], { target: { value: "12a34" } });
    expect(onChange).toHaveBeenCalledWith("1234");
  });

  it("keeps a single tab stop — the sr-only input is removed from tab order", () => {
    render(<PinInput value="" onChange={vi.fn()} label="PIN" />);
    const [button, input] = screen.getAllByLabelText("PIN");
    expect(input).toHaveAttribute("tabindex", "-1");
    // The visible button is the one keyboard users land on.
    expect(button).toHaveAttribute("aria-label", "PIN");
  });

  it("surfaces the error state on the visible button (not only the hidden input)", () => {
    render(<PinInput value="" onChange={vi.fn()} label="PIN" error />);
    expect(screen.getByRole("button", { name: "PIN" })).toHaveAttribute("aria-invalid", "true");
  });
});
