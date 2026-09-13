import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { LibraryToolbar } from "@/pages/browse/components/LibraryToolbar";
import { strings } from "@/lib/strings";

describe("LibraryToolbar", () => {
  it("renders the library header, count, and the shared sort/view controls", () => {
    render(
      <LibraryToolbar
        name="Movies"
        countLabel="2 items"
        sort="recent"
        view="grid"
        onSort={vi.fn()}
        onView={vi.fn()}
      />,
    );

    expect(screen.getByRole("heading", { name: "Movies" })).toBeInTheDocument();
    expect(screen.getByText("2 items")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.library.sortBy })).toHaveTextContent(
      strings.library.recentlyAdded,
    );
    expect(screen.getByRole("button", { name: strings.library.gridView })).toHaveAttribute("aria-pressed", "true");
  });

  it("routes sort and view changes to the caller", () => {
    const onSort = vi.fn();
    const onView = vi.fn();
    render(
      <LibraryToolbar name="Movies" countLabel="2 items" sort="recent" view="grid" onSort={onSort} onView={onView} />,
    );

    fireEvent.click(screen.getByRole("button", { name: strings.library.sortBy }));
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: strings.library.year }));
    expect(onSort).toHaveBeenCalledWith("year");

    fireEvent.click(screen.getByRole("button", { name: strings.library.listView }));
    expect(onView).toHaveBeenCalledWith("list");
  });
});
