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
});
