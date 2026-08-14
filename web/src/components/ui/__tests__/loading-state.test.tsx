import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { LoadingState } from "@/components/ui/loading-state";

describe("LoadingState", () => {
  it("announces a loading status and renders the optional label", () => {
    render(<LoadingState label="Loading libraries" />);
    expect(screen.getByRole("status")).toBeInTheDocument();
    expect(screen.getByText("Loading libraries")).toBeInTheDocument();
  });

  it("renders without a label", () => {
    render(<LoadingState />);
    expect(screen.getByRole("status")).toBeInTheDocument();
  });
});
