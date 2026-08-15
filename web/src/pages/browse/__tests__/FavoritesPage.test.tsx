import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeItem } from "@/test/factories";
import { strings } from "@/lib/strings";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { FavoritesPage } from "@/pages/browse/FavoritesPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";

const mocks = createClientMocks(clientRef.current!);

const favoritesMock = mocks("favorites.list.get");

// No router needed: navigation is a no-op for these assertions.
import type * as TanStackRouter from "@tanstack/react-router";

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => () => {} };
});

beforeEach(() => {
  favoritesMock.mockReset();
});

describe("FavoritesPage", () => {
  it("renders the favorited items", async () => {
    favoritesMock.mockResolvedValue(
      apiOk({
        items: [
          makeItem({ id: "i1", title: "Example Title", favorited: true }),
          makeItem({ id: "i2", title: "Example Title", favorited: true }),
          makeItem({ id: "i3", title: "Example Title", favorited: true }),
        ],
        total: 3,
        offset: 0,
        limit: 20,
      }),
    );

    renderWithProvider(<FavoritesPage />);

    expect(await screen.findByText("Favorites")).toBeInTheDocument();
    // The title renders both in the hover overlay and under the art.
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
  });

  it("loads more favorites when the list overflows a page", async () => {
    const page1 = Array.from({ length: 20 }, (_, i) => makeItem({ id: `p1-${i}`, title: `Fav ${i}` }));
    const page2 = [makeItem({ id: "p2-0", title: "Last One" })];
    favoritesMock
      .mockResolvedValueOnce(apiOk({ items: page1, total: 21, offset: 0, limit: 20 }))
      .mockResolvedValueOnce(apiOk({ items: page2, total: 21, offset: 20, limit: 20 }));

    renderWithProvider(<FavoritesPage />);

    fireEvent.click(await screen.findByRole("button", { name: strings.library.loadMore }));

    expect((await screen.findAllByText("Last One")).length).toBeGreaterThan(0);
    expect(favoritesMock).toHaveBeenCalledWith({ limit: 20, offset: 20 });
  });
});
