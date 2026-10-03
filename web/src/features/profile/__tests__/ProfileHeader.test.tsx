import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { ProfileHeader } from "@/features/profile/components/ProfileHeader";
import { strings } from "@/lib/strings";

describe("ProfileHeader", () => {
  it("renders the name, avatar, and persona badge", () => {
    render(<ProfileHeader displayName="Kiddo" kind="kid" avatarKey="12" />);
    expect(screen.getByRole("heading", { name: "Kiddo" })).toBeInTheDocument();
    expect(screen.getByText(strings.profile.kinds.kid)).toBeInTheDocument();
    expect(screen.getByRole("img", { name: "Kiddo" })).toBeInTheDocument();
  });

  it("falls back to the raw kind for an unknown persona", () => {
    render(<ProfileHeader displayName="Someone" kind="wizard" avatarKey={null} />);
    expect(screen.getByText("wizard")).toBeInTheDocument();
  });
});
