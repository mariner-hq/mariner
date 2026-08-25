import { describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import { renderWithProvider } from "@/test/render-page";
import { LibraryGrid } from "@/pages/browse/components/LibraryGrid";
import { makeItem, makeMovieEntry, makeShow, makeTvEntry } from "@/test/factories";
import { entryId } from "@/lib/library-item";
import { strings } from "@/lib/strings";

/** A TV entry with 6 episodes across its seasons — the episode-count meta
 *  line reads from the seasons subtree, not a show field. */
function makeShowEntry() {
  return makeTvEntry({
    show: makeShow({ id: "show-1", title: "Example Title", library_id: "lib-tv" }),
    seasons: [
      { season: { season_number: 1 }, episodes: [makeItem({ id: "e1" }), makeItem({ id: "e2" }), makeItem({ id: "e3" })] },
      { season: { season_number: 2 }, episodes: [makeItem({ id: "e4" }), makeItem({ id: "e5" }), makeItem({ id: "e6" })] },
    ],
  });
}

describe("LibraryGrid", () => {
  it("renders movie entries as poster cards with the Mariner-mark fallback", () => {
    const entry = makeMovieEntry({ id: "m1", title: "Example Title", poster_url: null });
    const { container } = renderWithProvider(<LibraryGrid entries={[entry]} view="grid" onSelect={() => {}} />);

    // The title renders both in the hover overlay and under the art.
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
    // No <img> when there is no art — the shared fallback frame renders instead.
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    expect(container.querySelector("[aria-hidden='true'] svg")).toBeInTheDocument();
  });

  it("renders show entries with the episode-count meta line", () => {
    renderWithProvider(<LibraryGrid entries={[makeShowEntry()]} view="grid" onSelect={() => {}} />);

    // The title renders both in the hover overlay and under the art.
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
    expect(screen.getByText("6 episodes")).toBeInTheDocument();
  });

  it("renders unified list rows for both entry types", () => {
    renderWithProvider(
      <LibraryGrid
        entries={[makeMovieEntry({ id: "m1", title: "Example Title", year: 2010 }), makeShowEntry()]}
        view="list"
        onSelect={() => {}}
      />,
    );

    expect(screen.getByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText("6 episodes")).toBeInTheDocument();
  });

  it("shows the empty state when there are no entries", () => {
    renderWithProvider(<LibraryGrid entries={[]} view="grid" onSelect={() => {}} />);

    expect(screen.getByText(strings.library.emptyTitle)).toBeInTheDocument();
  });

  it("fires onSelect with the entry when a card is clicked", () => {
    const onSelect = vi.fn();
    const entry = makeMovieEntry({ id: "m1", title: "Example Title" });
    renderWithProvider(<LibraryGrid entries={[entry]} view="grid" onSelect={onSelect} />);

    screen.getByRole("button", { name: "Open Example Title details" }).click();
    expect(onSelect).toHaveBeenCalledWith(entry);
    expect(entryId(onSelect.mock.calls[0][0])).toBe("m1");
  });

  it("gives movies the play affordance and both kinds the overflow menu", () => {
    const onPlay = vi.fn();
    renderWithProvider(
      <LibraryGrid
        entries={[makeMovieEntry({ id: "m1", title: "Example Title" }), makeShowEntry()]}
        view="grid"
        onSelect={() => {}}
        onPlay={onPlay}
        menuContent={(item) => <div>menu-{item.kind === "tv" ? "Example Title" : "Example Title"}</div>}
      />,
    );

    // Movie card: hover play + overflow menu trigger present.
    expect(screen.getByRole("button", { name: "Play Example Title" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "More actions for Example Title" })).toBeInTheDocument();
    // Show card: no play (plays open the show detail instead), but it gets
    // the overflow menu (add-to-collection etc.).
    expect(screen.queryByRole("button", { name: "Play Example Title" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "More actions for Example Title" })).toBeInTheDocument();
  });
});
