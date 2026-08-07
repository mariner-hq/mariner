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

  it("moves focus into the panel on open", () => {
    const { container } = render(<Dialog open={true} onOpenChange={() => {}} title="Resume" />);
    const panel = container.querySelector<HTMLElement>("div[tabindex='-1']");
    expect(panel).not.toBeNull();
    expect(document.activeElement).toBe(panel);
  });

  it("returns focus to the trigger on close", () => {
    const { rerender } = render(
      <>
        <button type="button">Trigger</button>
        <Dialog open={false} onOpenChange={() => {}} title="Resume" />
      </>,
    );
    const trigger = screen.getByRole("button", { name: "Trigger" });
    trigger.focus();

    rerender(
      <>
        <button type="button">Trigger</button>
        <Dialog open={true} onOpenChange={() => {}} title="Resume" />
      </>,
    );
    rerender(
      <>
        <button type="button">Trigger</button>
        <Dialog open={false} onOpenChange={() => {}} title="Resume" />
      </>,
    );
    expect(document.activeElement).toBe(trigger);
  });

  it("traps Tab: Shift+Tab from the panel wraps to the last control", () => {
    render(
      <Dialog open={true} onOpenChange={() => {}} title="Resume">
        <button type="button">First</button>
        <button type="button">Last</button>
      </Dialog>,
    );
    const panel = screen.getByRole("dialog");
    const last = screen.getByRole("button", { name: "Last" });

    fireEvent.keyDown(panel, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(last);
  });

  it("keeps the scrim out of the tab order", () => {
    render(<Dialog open={true} onOpenChange={() => {}} title="Resume" />);
    // Two "Close dialog" controls: the scrim (first in DOM) and the X button.
    const [backdrop, closeButton] = screen.getAllByLabelText("Close dialog");
    expect(backdrop).toHaveAttribute("tabindex", "-1");
    expect(closeButton).not.toHaveAttribute("tabindex");
  });
});
