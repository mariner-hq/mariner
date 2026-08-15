import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Input } from "@/components/ui/Input";

describe("Input", () => {
  it("renders with the given label association", () => {
    render(<label htmlFor="name">Name</label>);
    render(<Input id="name" placeholder="Ada" />);
    expect(screen.getByLabelText("Name")).toBeInTheDocument();
  });
});
