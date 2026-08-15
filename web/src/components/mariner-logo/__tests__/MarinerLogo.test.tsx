import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";

describe("MarinerLogo", () => {
  it("renders the brand mark", () => {
    const { container } = render(<MarinerLogo />);
    expect(container.querySelector("svg")).toBeInTheDocument();
  });

  it("renders the wordmark when showText is set", () => {
    const { container } = render(<MarinerLogo showText />);
    expect(container.querySelector("text")).toHaveTextContent("MARINER");
  });

  it("renders a background surface when bgFill is set", () => {
    const { container } = render(<MarinerLogo bgFill="default" />);
    expect(container.querySelector("rect")).not.toBeNull();
  });

  it("keeps gradient ids unique across instances (shell mounts two at once)", () => {
    const { container } = render(
      <>
        <MarinerLogo />
        <MarinerLogo />
      </>,
    );
    const ids = Array.from(container.querySelectorAll("[id]")).map((node) => node.getAttribute("id"));
    expect(new Set(ids).size).toBe(ids.length);
  });
});
