import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Textarea } from "@/components/ui/Textarea";

describe("Textarea", () => {
  it("renders with the given label association", () => {
    render(<label htmlFor="overview">Overview</label>);
    render(<Textarea id="overview" placeholder="A summary" />);
    expect(screen.getByLabelText("Overview")).toBeInTheDocument();
  });
});
