import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { SortMenu } from "@/components/browse/SortMenu";
import { strings } from "@/lib/strings";

const FIELDS = [
  { value: "title", label: "Title" },
  { value: "year", label: "Year" },
  { value: "rating", label: "Rating" },
] as const;

const isField = (field: string) => FIELDS.some((option) => option.value === field);
const fieldLabel = (field: string) =>
  FIELDS.find((option) => option.value === field)?.label ?? field;

function renderMenu(
  value: string,
  onChange = vi.fn(),
  fieldHint?: (field: string) => string | undefined,
) {
  render(
    <SortMenu
      label={strings.library.sortBy}
      value={value}
      onChange={onChange}
      fields={FIELDS}
      isField={isField}
      fieldLabel={fieldLabel}
      fieldHint={fieldHint}
      defaultField="title"
      tiebreakerField="year"
    />,
  );
  return onChange;
}

describe("SortMenu", () => {
  it("shows the primary sort on the trigger, sized with the rest of the toolbar", () => {
    renderMenu("rating_desc");

    const trigger = screen.getByRole("button", { name: strings.library.sortBy });
    expect(trigger).toHaveTextContent("Rating");
    // One shared height for every control in the toolbar row.
    expect(trigger.firstElementChild).toHaveClass("min-h-11");
  });

  it("falls back to the surface's default field for an unparseable list", () => {
    renderMenu("nonsense_sideways");

    expect(screen.getByRole("button", { name: strings.library.sortBy })).toHaveTextContent("Title");
  });

  it("flips the direction of one level", () => {
    const onChange = renderMenu("title_asc");

    fireEvent.click(screen.getByRole("button", { name: strings.library.sortBy }));
    fireEvent.click(screen.getByRole("button", { name: strings.browse.sortAscending }));

    expect(onChange).toHaveBeenCalledWith("title_desc");
  });

  it("adds an ordered tiebreaker", () => {
    const onChange = renderMenu("title_asc");

    fireEvent.click(screen.getByRole("button", { name: strings.library.sortBy }));
    fireEvent.click(screen.getByRole("button", { name: strings.browse.addTiebreaker }));

    expect(onChange).toHaveBeenCalledWith("title_asc,year_desc");
  });

  it("changes a level's field in place", () => {
    const onChange = renderMenu("title_asc,year_desc");

    fireEvent.click(screen.getByRole("button", { name: strings.library.sortBy }));
    fireEvent.change(screen.getByLabelText(strings.browse.sortPrimary), {
      target: { value: "rating" },
    });

    expect(onChange).toHaveBeenCalledWith("rating_asc,year_desc");
  });

  it("removes a tiebreaker without touching the primary key", () => {
    const onChange = renderMenu("title_asc,year_desc");

    fireEvent.click(screen.getByRole("button", { name: strings.library.sortBy }));
    // The primary key cannot be removed — only tiebreakers offer the control.
    fireEvent.click(screen.getAllByRole("button", { name: strings.browse.removeSort })[0]);

    expect(onChange).toHaveBeenCalledWith("year_desc");
  });

  it("shows a field's help text under its level", () => {
    renderMenu("rating_desc", vi.fn(), (field) =>
      field === "rating" ? "Single-source rating" : undefined,
    );

    fireEvent.click(screen.getByRole("button", { name: strings.library.sortBy }));

    expect(screen.getByText("Single-source rating")).toBeInTheDocument();
  });
});
