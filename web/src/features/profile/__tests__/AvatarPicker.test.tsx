import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { AvatarPicker } from "@/features/profile/components/AvatarPicker";
import { strings } from "@/lib/strings";

describe("AvatarPicker", () => {
  it("selects a built-in key", () => {
    const onSelect = vi.fn();
    render(<AvatarPicker value={null} displayName="Alice" onSelect={onSelect} />);

    fireEvent.click(screen.getByRole("radio", { name: "12" }));
    expect(onSelect).toHaveBeenCalledWith("12");
  });

  it("offers the initials fallback", () => {
    const onSelect = vi.fn();
    render(<AvatarPicker value="12" displayName="Alice" onSelect={onSelect} />);

    const initials = screen.getByRole("radio", { name: strings.profile.avatar.initials });
    expect(initials).toHaveTextContent("A");
    fireEvent.click(initials);
    expect(onSelect).toHaveBeenCalledWith(null);
  });
});
