import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { AvatarPicker } from "@/features/profile/components/AvatarPicker";
import { strings } from "@/lib/strings";

describe("AvatarPicker", () => {
  it("offers the two named portraits first and preserves existing avatar selections", () => {
    const onSelect = vi.fn();
    render(<AvatarPicker value="1" displayName="Alice" onSelect={onSelect} />);
    const [nour, zaina, first] = screen.getAllByRole("radio");
    expect(nour).toHaveAccessibleName("NourAlhadi");
    expect(zaina).toHaveAccessibleName("Zaina");
    expect(first).toHaveAccessibleName("Avatar 1");
    expect(first).toBeChecked();
    fireEvent.click(screen.getByRole("radio", { name: "Zaina" }));
    expect(onSelect).toHaveBeenCalledWith("39");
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
