import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { LibraryGrid } from "@/pages/browse/components/LibraryGrid";
import { makeItem } from "@/test/factories";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ShowResponse = components["schemas"]["ShowResponse"];

function makeShow(): ShowResponse {
  return {
    id: "show-1",
    title: "Example Title",
    episode_count: 6,
    library_id: "lib-tv",
    created_at: 1,
    updated_at: 1,
  };
}

describe("LibraryGrid", () => {
  it("renders movie entries as poster cards with the Mariner-mark fallback", () => {
    const item = makeItem({ id: "m1", title: "Example Title", poster_url: null });
    const { container } = render(<LibraryGrid entries={[item]} view="grid" onSelect={() => {}} />);

    // The title renders both in the hover overlay and under the art.
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
    // No <img> when there is no art — the shared fallback frame renders instead.
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    expect(container.querySelector("[aria-hidden='true'] svg")).toBeInTheDocument();
  });

  it("renders show entries with the episode-count meta line", () => {
    render(<LibraryGrid entries={[makeShow()]} view="grid" onSelect={() => {}} />);

    // The title renders both in the hover overlay and under the art.
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
    expect(screen.getByText("6 episodes")).toBeInTheDocument();
  });

  it("renders unified list rows for both entry types", () => {
    render(
      <LibraryGrid entries={[makeItem({ id: "m1", title: "Example Title", year: 2010 }), makeShow()]} view="list" onSelect={() => {}} />,
    );

    expect(screen.getByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText("6 episodes")).toBeInTheDocument();
  });

  it("shows the empty state when there are no entries", () => {
    render(<LibraryGrid entries={[]} view="grid" onSelect={() => {}} />);

    expect(screen.getByText(strings.library.emptyTitle)).toBeInTheDocument();
  });

  it("fires onSelect when a card is clicked", () => {
    const onSelect = vi.fn();
    render(<LibraryGrid entries={[makeItem({ id: "m1", title: "Example Title" })]} view="grid" onSelect={onSelect} />);

    screen.getByRole("button", { name: "Open Example Title details" }).click();
    expect(onSelect).toHaveBeenCalledWith("m1");
  });

  it("gives movies the play affordance and both kinds the overflow menu", () => {
    const onPlay = vi.fn();
    render(
      <LibraryGrid
        entries={[makeItem({ id: "m1", title: "Example Title" }), makeShow()]}
        view="grid"
        onSelect={() => {}}
        onPlay={onPlay}
        menuContent={(item) => <div>menu-{item.title}</div>}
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
