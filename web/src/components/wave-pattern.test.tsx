import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { WavePattern } from "@/components/wave-pattern";

describe("WavePattern", () => {
  it("renders the brand glyph", () => {
    const { container } = render(<WavePattern />);
    expect(container.querySelector("svg")).toBeInTheDocument();
  });
});
