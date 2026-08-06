import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Select } from "@/components/ui/select";

describe("Select", () => {
  it("renders its options", () => {
    render(<Select options={["movie", "tv"]} />);
    expect(screen.getByRole("combobox")).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "movie" })).toBeInTheDocument();
  });
});
