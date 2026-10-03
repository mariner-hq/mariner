import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { AvatarPicker } from "@/features/profile/components/AvatarPicker";
import { AVATAR_KEYS } from "@/features/profile/lib/avatar-art";
import { strings } from "@/lib/strings";

describe("AvatarPicker", () => {
  it("selects a built-in key", () => {
    const onSelect = vi.fn();
    render(<AvatarPicker value={null} displayName="Alice" onSelect={onSelect} />);

    const key = "12";
    const option = strings.profile.avatar.option(AVATAR_KEYS.indexOf(key) + 1);
    fireEvent.click(screen.getByRole("radio", { name: option }));
    expect(onSelect).toHaveBeenCalledWith(key);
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
