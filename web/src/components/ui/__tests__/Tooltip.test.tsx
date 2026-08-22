import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { Tooltip } from "../Tooltip";

describe("Tooltip", () => {
  it("renders children and shows content on hover", () => {
    render(
      <Tooltip content="Help text">
        <button>Hover me</button>
      </Tooltip>,
    );
    expect(screen.getByText("Hover me")).toBeInTheDocument();
    expect(screen.queryByText("Help text")).not.toBeInTheDocument();
    fireEvent.mouseEnter(screen.getByText("Hover me"));
    expect(screen.getByText("Help text")).toBeInTheDocument();
    fireEvent.mouseLeave(screen.getByText("Hover me"));
    expect(screen.queryByText("Help text")).not.toBeInTheDocument();
  });

  it("positions content on the specified side", () => {
    render(
      <Tooltip content="Bottom" side="bottom">
        <span>Target</span>
      </Tooltip>,
    );
    fireEvent.mouseEnter(screen.getByText("Target"));
    // The tooltip content div itself has the positioning class.
    expect(screen.getByText("Bottom").className).toContain("top-full");
  });

  it("sizes to its content (single line) with a bounded max width", () => {
    render(
      <Tooltip content="Shrink to fit">
        <span>Target</span>
      </Tooltip>,
    );
    fireEvent.mouseEnter(screen.getByText("Target"));
    const bubble = screen.getByText("Shrink to fit");
    // Short text stays on one line (w-max) instead of stacking into a tall
    // narrow column; long explanations wrap only at the max-w-md cap.
    expect(bubble.className).toContain("w-max");
    expect(bubble.className).toContain("max-w-md");
  });

  it("shows content on focus and hides on blur", () => {
    render(
      <Tooltip content="Focus help">
        <button>Focus me</button>
      </Tooltip>,
    );
    fireEvent.focus(screen.getByText("Focus me"));
    expect(screen.getByText("Focus help")).toBeInTheDocument();
    fireEvent.blur(screen.getByText("Focus me"));
    expect(screen.queryByText("Focus help")).not.toBeInTheDocument();
  });

  it("wires the trigger to the bubble for assistive tech", () => {
    render(
      <Tooltip content="Accessible help">
        <button>Target</button>
      </Tooltip>,
    );
    const trigger = screen.getByRole("button", { name: "Target" });
    expect(trigger).not.toHaveAttribute("aria-describedby");

    fireEvent.mouseEnter(trigger);
    const bubble = screen.getByRole("tooltip");
    expect(bubble).toHaveTextContent("Accessible help");
    // The trigger references the bubble while it is open, so screen readers
    // announce the content on focus; closing removes the reference.
    expect(trigger).toHaveAttribute("aria-describedby", bubble.id);

    fireEvent.mouseLeave(trigger);
    expect(trigger).not.toHaveAttribute("aria-describedby");
  });
});
