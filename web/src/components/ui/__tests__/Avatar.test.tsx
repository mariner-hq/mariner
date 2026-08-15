import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Avatar } from "@/components/ui/Avatar";

describe("Example Title", () => {
  it("falls back to initials when there is no photo", () => {
    render(<Avatar name="Alice Wren" />);
    expect(screen.getByText("AW")).toBeInTheDocument();
  });

  it("exposes one accessible name without a photo (initials are presentational)", () => {
    render(<Avatar name="Alice Wren" />);
    expect(screen.getByRole("img", { name: "Alice Wren" })).toBeInTheDocument();
  });

  it("folds the presence status into the accessible name", () => {
    render(<Avatar name="Alice Wren" presence="online" />);
    expect(screen.getByRole("img", { name: "Alice Wren, Online" })).toBeInTheDocument();
  });

  it("keeps the name when the photo is present", () => {
    render(<Avatar name="Alice Wren" src="https://picsum.photos/seed/alice/96/96" />);
    expect(screen.getByRole("img", { name: "Alice Wren" })).toBeInTheDocument();
  });
});
