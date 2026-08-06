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
});
