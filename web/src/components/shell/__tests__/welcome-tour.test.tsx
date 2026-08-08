import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { WelcomeTour } from "@/components/shell/welcome-tour";

describe("WelcomeTour", () => {
  it("walks through the steps and dismisses", () => {
    const onDismiss = vi.fn();
    render(<WelcomeTour onDismiss={onDismiss} />);

    expect(screen.getByText("Browse your library")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(screen.getByText("Search anything")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(screen.getByText("Invite the family")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Got it" }));
    expect(onDismiss).toHaveBeenCalledOnce();
  });
});
