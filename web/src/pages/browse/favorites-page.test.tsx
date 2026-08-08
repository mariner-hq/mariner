import { beforeEach, describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import { FavoritesPage } from "@/pages/browse/FavoritesPage";
import { renderWithProvider } from "@/test/render-page";

vi.mock("@/lib/client", () => ({
  client: {
    favorites: { list: { get: vi.fn() } },
  },
}));

import { client } from "@/lib/client";
import { apiOk } from "@/test/api";

const favoritesMock = vi.mocked(client.favorites.list.get);

// No router needed: navigation is a no-op for these assertions.
import type * as TanStackRouter from "@tanstack/react-router";

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => () => {} };
});

function item(id: string, title: string) {
  return {
    id,
    library_id: "lib-1",
    path: "/media/movies/movie.mkv",
    title,
    updated_at: 0,
    size: 1,
    mtime: 0,
    missing_since: null,
    created_at: 0,
    has_overrides: false,
    genres: [],
    cast: [],
    crew: [],
    favorited: true,
  };
}

beforeEach(() => {
  favoritesMock.mockReset();
});

describe("FavoritesPage", () => {
  it("renders the favorited items", async () => {
    favoritesMock.mockResolvedValue(
      apiOk({
        items: [item("i1", "The Silent Void"), item("i2", "True North"), item("i3", "Deep Field")],
        total: 3,
        offset: 0,
        limit: 20,
      }),
    );

    renderWithProvider(<FavoritesPage />);

    expect(await screen.findByText("Favorites")).toBeInTheDocument();
    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByText("True North")).toBeInTheDocument();
    expect(screen.getByText("Deep Field")).toBeInTheDocument();
  });
});
