import { beforeEach, describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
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
import { PersonPage } from "../PersonPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { makeMovieEntry } from "@/test/factories";
import { strings } from "@/lib/strings";
import { DEFAULT_SORT } from "@/lib/browse-model";
import { validateBrowseSearch } from "@/lib/browse-search";
import { BROWSE_PAGE_SIZE } from "@/hooks/use-browse";

const mocks = createClientMocks(clientRef.current!);
const personGetMock = mocks("people.getById.get");
const browseListMock = mocks("browse.list.post");

const PERSON = {
  id: "person-1",
  name: "Actor One",
  credit_count: 1,
  headshot_url: null,
  created_at: 1,
  updated_at: 1,
};

beforeEach(() => {
  personGetMock.mockReset();
  browseListMock.mockReset();
  browseListMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: BROWSE_PAGE_SIZE }));
});

function renderPersonPage(id = "person-1") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const personRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/person/$id",
    validateSearch: (search: Record<string, unknown>) => validateBrowseSearch(search, DEFAULT_SORT),
    component: PersonPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([personRoute])])]),
    history: createMemoryHistory({ initialEntries: [`/person/${id}`] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("PersonPage", () => {
  it("renders the person, credit count, and their credited items with roles", async () => {
    personGetMock.mockResolvedValue(apiOk(PERSON));
    browseListMock.mockResolvedValue(
      apiOk({
        items: [
          makeMovieEntry({
            id: "item-1",
            title: "Example Title",
            cast: [{ id: "c-1", person_id: "person-1", name: "Actor One", character_name: "Hero", billing_order: 1, headshot_url: null }],
          }),
        ],
        total: 1,
        offset: 0,
        limit: BROWSE_PAGE_SIZE,
      }),
    );

    renderPersonPage();

    expect(await screen.findByRole("heading", { name: "Actor One" })).toBeInTheDocument();
    expect(screen.getByText(strings.person.credits(1))).toBeInTheDocument();
    // The title renders both in the hover overlay and under the art.
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
    expect(screen.getByText("Hero")).toBeInTheDocument();
    expect(browseListMock).toHaveBeenCalledWith(
      expect.objectContaining({ scope: { kind: "person", id: "person-1" } }),
    );
  });

  it("shows the not-found state when the person is missing", async () => {
    personGetMock.mockRejectedValue({ code: "not_found", message: "Not found" });

    renderPersonPage("missing-person");

    expect(await screen.findByText(strings.person.notFound)).toBeInTheDocument();
  });
});
