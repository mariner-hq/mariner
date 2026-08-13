import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { ShowGrid } from "@/pages/browse/components/show-grid";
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

describe("ShowGrid", () => {
  it("renders the shared Mariner-mark fallback for shows without a poster (grid)", () => {
    const { container } = render(
      <ShowGrid shows={[makeShow()]} isLoading={false} view="grid" onSelect={() => {}} />,
    );

    // The aria-hidden fallback frame contains the brand mark, not a broken glyph.
    expect(container.querySelector("[aria-hidden='true'] svg")).toBeInTheDocument();
    expect(screen.getByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText("6 episodes")).toBeInTheDocument();
  });

  it("renders the shared fallback in list view too", () => {
    const { container } = render(
      <ShowGrid shows={[makeShow()]} isLoading={false} view="list" onSelect={() => {}} />,
    );

    expect(container.querySelector("[aria-hidden='true'] svg")).toBeInTheDocument();
  });

  it("renders the empty state when there are no shows", () => {
    render(<ShowGrid shows={[]} isLoading={false} view="grid" onSelect={() => {}} />);

    expect(screen.getByText(strings.library.emptyTitle)).toBeInTheDocument();
  });
});
