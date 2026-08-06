import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { Dialog } from "@/components/ui/dialog";

describe("Dialog", () => {
  it("renders nothing while closed, then the title when opened", () => {
    const { rerender } = render(<Dialog open={false} onOpenChange={() => {}} title="Resume" />);
    expect(screen.queryByText("Resume")).not.toBeInTheDocument();

    rerender(<Dialog open={true} onOpenChange={() => {}} title="Resume" />);
    expect(screen.getByText("Resume")).toBeInTheDocument();
  });

  it("closes on Escape", () => {
    const onOpenChange = vi.fn();
    render(<Dialog open={true} onOpenChange={onOpenChange} title="Resume" />);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });
});
