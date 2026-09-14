import { describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";
import { filterParams, setListParam, setNumberParam } from "@/lib/browse-model";
import { FilterChips } from "@/components/browse/FilterChips";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const GENRE = {
  id: "g-1",
  name: "Adventure",
  item_count: 3,
  image_url: null,
  created_at: 1,
  updated_at: 1,
};

describe("FilterChips", () => {
  it("derives chip text from the clauses (genre ids resolve to names)", async () => {
    mocks("genres.list.get").mockResolvedValue(apiOk([GENRE]));
    const params = setListParam(setNumberParam({}, "year", "gte", "2010"), "genre", ["g-1"]);

    renderWithProvider(<FilterChips filters={params} onChange={vi.fn()} />);

    expect(await screen.findByText(strings.browse.filterGenreChip("Adventure"))).toBeInTheDocument();
    expect(screen.getByText(strings.browse.filterYearFrom(2010))).toBeInTheDocument();
  });

  it("removes exactly the chip that was clicked", async () => {
    mocks("genres.list.get").mockResolvedValue(apiOk([GENRE]));
    const params = filterParams({ year_gte: "2010", kind_in: "movie" });
    const onChange = vi.fn();

    renderWithProvider(<FilterChips filters={params} onChange={onChange} />);
    const removeButtons = await screen.findAllByRole("button", {
      name: new RegExp(strings.browse.removeFilter),
    });
    fireEvent.click(removeButtons[0]);

    expect(onChange).toHaveBeenCalledWith({ kind_in: "movie" });
  });

  it("clears every filter at once", async () => {
    mocks("genres.list.get").mockResolvedValue(apiOk([]));
    const onChange = vi.fn();

    renderWithProvider(<FilterChips filters={filterParams({ year_gte: "2010" })} onChange={onChange} />);
    fireEvent.click(await screen.findByRole("button", { name: strings.browse.clearAll }));

    expect(onChange).toHaveBeenCalledWith({});
  });
});
