import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";

import { SecretInput } from "@/components/ui/SecretInput";

describe("SecretInput", () => {
  it("masks the value by default and reveals it on toggle", () => {
    render(<SecretInput id="s" aria-label="API key" value="sk-123" onChange={() => {}} />);
    const input = screen.getByLabelText("API key");
    expect(input).toHaveAttribute("type", "password");
    fireEvent.click(screen.getByRole("button", { name: "Show" }));
    expect(input).toHaveAttribute("type", "text");
  });

  it("copies the current value", () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    render(<SecretInput id="s" aria-label="API key" value="sk-123" onChange={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    expect(writeText).toHaveBeenCalledWith("sk-123");
  });

  it("offers a clear affordance for a stored secret", () => {
    const onChange = vi.fn();
    render(<SecretInput id="s" aria-label="API key" value="" onChange={onChange} isSet />);
    fireEvent.click(screen.getByRole("button", { name: "Clear" }));
    expect(onChange).toHaveBeenCalledWith("");
  });

  it("has no clear affordance when nothing is stored", () => {
    render(<SecretInput id="s" aria-label="API key" value="" onChange={() => {}} />);
    expect(screen.queryByRole("button", { name: "Clear" })).toBeNull();
  });

  it("hides the clear affordance when allowClear is false", () => {
    render(
      <SecretInput id="s" aria-label="API key" value="" onChange={() => {}} isSet allowClear={false} />,
    );
    expect(screen.queryByRole("button", { name: "Clear" })).toBeNull();
    expect(screen.getByLabelText("API key")).toHaveAttribute("placeholder", "•••••••• (set)");
  });

  it("uses an explicit placeholder and disables controls when requested", () => {
    render(
      <SecretInput
        id="s"
        aria-label="API key"
        value=""
        onChange={() => {}}
        disabled
        placeholder="Checking…"
      />,
    );
    const input = screen.getByLabelText("API key");
    expect(input).toHaveAttribute("placeholder", "Checking…");
    expect(input).toBeDisabled();
    expect(screen.getByRole("button", { name: "Show" })).toBeDisabled();
  });
});
