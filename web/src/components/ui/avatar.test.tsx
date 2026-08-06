import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Avatar } from "@/components/ui/avatar";

describe("Avatar", () => {
  it("falls back to initials when there is no photo", () => {
    render(<Avatar name="Alice Wren" />);
    expect(screen.getByText("AW")).toBeInTheDocument();
  });
});
