import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { SortMenu } from "@/components/browse/SortMenu";

const OPTIONS = [
  { value: "recent", label: "Recently Added" },
  { value: "title", label: "Title" },
  { value: "year", label: "Year" },
] as const;

describe("SortMenu", () => {
  it("shows the active option's label on the trigger", () => {
    render(<SortMenu label="Sort" value="title" options={OPTIONS} onChange={vi.fn()} />);

    expect(screen.getByRole("button", { name: "Sort" })).toHaveTextContent("Title");
  });

  it("reports the chosen option and marks the active one checked", () => {
    const onChange = vi.fn();
    render(<SortMenu label="Sort" value="recent" options={OPTIONS} onChange={onChange} />);

    fireEvent.click(screen.getByRole("button", { name: "Sort" }));
    expect(screen.getByRole("menuitemcheckbox", { name: "Recently Added" })).toHaveAttribute(
      "aria-checked",
      "true",
    );
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: "Year" }));

    expect(onChange).toHaveBeenCalledWith("year");
  });
});
