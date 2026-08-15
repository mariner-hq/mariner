import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { MarinerLogoLight } from "@/components/mariner-logo/MarinerLogoLight";

describe("MarinerLogoLight", () => {
  it("renders the brand mark", () => {
    const { container } = render(<MarinerLogoLight />);
    expect(container.querySelector("svg")).toBeInTheDocument();
  });

  it("renders the wordmark when showText is set", () => {
    const { container } = render(<MarinerLogoLight showText />);
    expect(container.querySelector("text")).toHaveTextContent("MARINER");
  });

  it("keeps gradient ids unique across instances", () => {
    const { container } = render(
      <>
        <MarinerLogoLight />
        <MarinerLogoLight />
      </>,
    );
    const ids = Array.from(container.querySelectorAll("[id]")).map((node) => node.getAttribute("id"));
    expect(new Set(ids).size).toBe(ids.length);
  });
});
