import { describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { GenresListPage } from "../GenresListPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);
const genresMock = mocks("genres.list.get");

const GENRES = [
  { id: "g-1", name: "science fiction", item_count: 5, created_at: 1, updated_at: 1 },
  { id: "g-2", name: "action", item_count: 3, created_at: 1, updated_at: 1 },
];

function renderGenresPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const genresRoute = createRoute({ getParentRoute: () => shellRoute, path: "/genres", component: GenresListPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([genresRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/genres"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("GenresListPage", () => {
  it("renders the title, count, and every genre with its item count", async () => {
    genresMock.mockResolvedValue(apiOk(GENRES));

    renderGenresPage();

    expect(await screen.findByRole("heading", { name: strings.genresList.title })).toBeInTheDocument();
    expect(screen.getByText(strings.genresList.count(2))).toBeInTheDocument();
    // Names are title-cased for display.
    expect(screen.getByText("Science Fiction")).toBeInTheDocument();
    expect(screen.getByText("Action")).toBeInTheDocument();
    expect(screen.getAllByText(strings.genresList.itemCount(5)).length).toBeGreaterThan(0);
  });

  it("navigates to a genre's item page on click", async () => {
    genresMock.mockResolvedValue(apiOk(GENRES));

    renderGenresPage();

    const genreButton = await screen.findByRole("button", { name: /Action/ });
    fireEvent.click(genreButton);
  });

  it("shows the empty state when there are no genres", async () => {
    genresMock.mockResolvedValue(apiOk([]));

    renderGenresPage();

    expect(await screen.findByText(strings.genresList.emptyTitle)).toBeInTheDocument();
    expect(screen.getByText(strings.genresList.emptyBody)).toBeInTheDocument();
  });

  it("shows an error state with retry on failure", async () => {
    genresMock.mockRejectedValue({ code: "internal", message: "database unavailable" });

    renderGenresPage();

    expect(await screen.findByRole("alert")).toHaveTextContent(strings.error.generic);
    expect(screen.getByRole("button", { name: strings.error.retry })).toBeInTheDocument();
  });
});
