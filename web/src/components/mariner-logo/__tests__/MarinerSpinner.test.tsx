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

  it("keeps gradient and animation ids unique across instances", () => {
    const { container } = render(
      <>
        <MarinerSpinner />
        <MarinerSpinner />
      </>,
    );
    const ids = Array.from(container.querySelectorAll("[id]")).map((el) => el.getAttribute("id"));
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("emits a scoped <style> tag with animation keyframes", () => {
    const { container } = render(<MarinerSpinner />);
    const style = container.querySelector("style");
    expect(style).not.toBeNull();
    expect(style!.textContent).toMatch(/@keyframes/);
    expect(style!.textContent).toMatch(/spin/);
    expect(style!.textContent).toMatch(/waveBob/);
  });
});
