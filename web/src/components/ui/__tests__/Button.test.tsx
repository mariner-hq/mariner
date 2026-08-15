import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Button } from "@/components/ui/Button";

describe("Button", () => {
  it("renders its label", () => {
    render(<Button>Sign in</Button>);
    expect(screen.getByRole("button", { name: "Sign in" })).toBeInTheDocument();
  });

  it("applies the accent variant", () => {
    render(<Button variant="accent">Play</Button>);
    expect(screen.getByRole("button", { name: "Play" })).toHaveClass("bg-accent-sea-glass");
  });
});
