import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Label } from "@/components/ui/label";

describe("Label", () => {
  it("renders its text", () => {
    render(<Label htmlFor="x">Username</Label>);
    expect(screen.getByText("Username")).toBeInTheDocument();
  });
});
