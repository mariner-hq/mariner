import { describe, expect, it, vi } from "vitest";
import { useState } from "react";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";
import { FilterSheet } from "@/components/browse/FilterSheet";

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

/** The sheet's write path is stateful (the URL is the state), so the harness
 *  feeds every change back in. */
function Harness({ onParams }: { onParams?: (params: Record<string, string>) => void }) {
  const [params, setParams] = useState<Record<string, string>>({});
  return (
    <FilterSheet
      filters={params}
      onChange={(next) => {
        setParams(next);
        onParams?.(next);
      }}
    />
  );
}

async function openSheet() {
  mocks("genres.list.get").mockResolvedValue(apiOk([GENRE]));
  const onParams = vi.fn();
  renderWithProvider(<Harness onParams={onParams} />);
  fireEvent.click(screen.getByRole("button", { name: strings.browse.filtersTitle }));
  return { onParams, sheet: await screen.findByRole("dialog", { name: strings.browse.filtersTitle }) };
}

describe("FilterSheet", () => {
  it("uses canonical language and country codes from constrained selectors", async () => {
    const { sheet, onParams } = await openSheet();
    fireEvent.change(within(sheet).getByRole("combobox", { name: strings.browse.filterLanguage }), { target: { value: "fr" } });
    fireEvent.change(within(sheet).getByRole("combobox", { name: strings.browse.filterCountry }), { target: { value: "CA" } });
    expect(onParams).toHaveBeenLastCalledWith({ original_language_eq: "fr", country_eq: "CA" });
  });

  it("adds and removes the unmatched clause", async () => {
    const { onParams, sheet } = await openSheet();
    const chip = within(sheet).getByRole("button", { name: strings.browse.filterUnmatched });
    fireEvent.click(chip);
    expect(onParams).toHaveBeenLastCalledWith({ unmatched_eq: "true" });
    fireEvent.click(chip);
    expect(onParams).toHaveBeenLastCalledWith({});
  });

  it("writes one readable param per chosen criterion", async () => {
    const { onParams, sheet } = await openSheet();

    fireEvent.click(await within(sheet).findByRole("button", { name: "Adventure" }));
    expect(onParams).toHaveBeenLastCalledWith({ genre_in: "g-1" });

    fireEvent.click(within(sheet).getByRole("button", { name: strings.libraryTypes.movie }));
    expect(onParams).toHaveBeenLastCalledWith({ genre_in: "g-1", kind_in: "movie" });
  });

  it("writes a year range as two independent bounds", async () => {
    const { onParams, sheet } = await openSheet();

    fireEvent.change(within(sheet).getByLabelText(strings.browse.rangeFrom), {
      target: { value: "1990" },
    });
    expect(onParams).toHaveBeenLastCalledWith({ year_gte: "1990" });

    fireEvent.change(within(sheet).getByLabelText(strings.browse.rangeTo), {
      target: { value: "1999" },
    });
    expect(onParams).toHaveBeenLastCalledWith({ year_gte: "1990", year_lte: "1999" });

    fireEvent.change(within(sheet).getByLabelText(strings.browse.rangeFrom), { target: { value: "" } });
    expect(onParams).toHaveBeenLastCalledWith({ year_lte: "1999" });
  });

  it("treats a studio filter as a contains clause", async () => {
    const { onParams, sheet } = await openSheet();

    fireEvent.change(within(sheet).getByLabelText(strings.browse.filterCompany), {
      target: { value: " A24 " },
    });

    expect(onParams).toHaveBeenLastCalledWith({ company_contains: "A24" });
  });

  it("filters by library and by person", async () => {
    mocks("libraries.list.get").mockResolvedValue(
      apiOk([{ id: "lib-1", name: "Family Films", item_count: 0, created_at: 1, updated_at: 1 }]),
    );
    mocks("search.list.get").mockResolvedValue(
      apiOk({
        items: [],
        total: 0,
        offset: 0,
        limit: 8,
        people: [{ id: "p-1", name: "Keanu Reeves", credit_count: 1, created_at: 1, updated_at: 1 }],
      }),
    );
    const { onParams, sheet } = await openSheet();

    fireEvent.click(await within(sheet).findByRole("button", { name: /Family Films/ }));
    expect(onParams).toHaveBeenLastCalledWith({ library_in: "lib-1" });

    fireEvent.change(within(sheet).getByLabelText(strings.browse.filterPerson), {
      target: { value: "keanu" },
    });
    fireEvent.click(await within(sheet).findByRole("button", { name: "Keanu Reeves" }));
    await waitFor(() => expect(onParams).toHaveBeenLastCalledWith({ library_in: "lib-1", person_in: "p-1" }));
  });
});
