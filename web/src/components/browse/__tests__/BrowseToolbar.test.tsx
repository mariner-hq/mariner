import { describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";
import { BrowseToolbar } from "@/components/browse/BrowseToolbar";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

describe("BrowseToolbar", () => {
  it("renders the heading and every control a surface opts into", async () => {
    mocks("genres.list.get").mockResolvedValue(apiOk([]));
    renderWithProvider(
      <BrowseToolbar
        heading={<h1>Movies</h1>}
        sort="title_asc"
        filters={{}}
        view="grid"
        onSortChange={vi.fn()}
        onFiltersChange={vi.fn()}
        onViewChange={vi.fn()}
      />,
    );

    expect(screen.getByRole("heading", { name: "Movies" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.browse.filtersTitle })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.library.sortBy })).toBeInTheDocument();
    expect(screen.getByRole("group", { name: strings.library.viewMode })).toBeInTheDocument();
  });

  it("omits the controls a surface has no vocabulary for", async () => {
    // The people index has no clause params and one layout: no filter trigger,
    // no view switcher — and no no-op callbacks to fake them.
    renderWithProvider(
      <BrowseToolbar sort="credits_desc" onSortChange={vi.fn()} actions={<span>role chips</span>} />,
    );

    expect(screen.queryByRole("button", { name: strings.browse.filtersTitle })).not.toBeInTheDocument();
    expect(screen.queryByRole("group", { name: strings.library.viewMode })).not.toBeInTheDocument();
    expect(screen.getByText("role chips")).toBeInTheDocument();
  });

  it("reports a view change from the switcher", async () => {
    const onViewChange = vi.fn();
    renderWithProvider(
      <BrowseToolbar sort="title_asc" view="grid" onSortChange={vi.fn()} onViewChange={onViewChange} />,
    );

    fireEvent.click(screen.getByRole("button", { name: strings.library.listView }));

    expect(onViewChange).toHaveBeenCalledWith("list");
  });
});
