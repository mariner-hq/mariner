import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { MarinerSpinner } from "@/components/mariner-logo/MarinerSpinner";

describe("MarinerSpinner", () => {
  it("renders the animated SVG", () => {
    const { container } = render(<MarinerSpinner />);
    expect(container.querySelector("svg")).toBeInTheDocument();
  });

  it("applies custom size", () => {
    const { container } = render(<MarinerSpinner size={200} />);
    const svg = container.querySelector("svg")!;
    expect(svg.getAttribute("width")).toBe("200");
  });

  it("applies custom className", () => {
    const { container } = render(<MarinerSpinner className="my-spinner" />);
    const svg = container.querySelector("svg")!;
    expect(svg.classList.contains("my-spinner")).toBe(true);
  });

  it("renders a background rect when bgFill is set", () => {
    const { container } = render(<MarinerSpinner bgFill="default" />);
    expect(container.querySelector("rect")).not.toBeNull();
  });

  it("lets a player override the bearing colour without changing other spinners", () => {
    const { container } = render(
      <>
        <MarinerSpinner accentColor="currentColor" />
        <MarinerSpinner />
      </>,
    );
    const marks = container.querySelectorAll("svg svg");
    expect(marks[0]).toHaveAttribute("fill", "currentColor");
    expect(marks[1]).toHaveAttribute("fill", "var(--theme-accent-sea-glass)");
  });

  it("uses the supplied period for the orbit", () => {
    const { container } = render(<MarinerSpinner speed={2} />);
    expect(container.querySelector<SVGGElement>(".port-light-loader")?.style.getPropertyValue("--orbit-period")).toBe("2s");
  });
});
