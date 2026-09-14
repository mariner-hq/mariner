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
import { PeopleListPage } from "../PeopleListPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { makePerson } from "@/test/factories";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);
const peopleMock = mocks("people.list.get");

const PEOPLE = [
  makePerson({ id: "p-1", name: "ahmed khan", credit_count: 12 }),
  makePerson({ id: "p-2", name: "jane doe", credit_count: 3 }),
];

function renderPeoplePage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const peopleRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/people",
    // Mirrors the real route: every search field is validated at the boundary.
    validateSearch: (search: Record<string, unknown>) => ({
      sort: typeof search.sort === "string" && search.sort.length > 0 ? search.sort : "credits_desc",
      roles: typeof search.roles === "string" ? search.roles : "",
      view: search.view === "list" ? "list" : "grid",
    }),
    component: PeopleListPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([peopleRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/people"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("PeopleListPage", () => {
  it("renders the title, total count, and every person with their credits", async () => {
    peopleMock.mockResolvedValue(apiOk({ people: PEOPLE, total: PEOPLE.length, offset: 0, limit: 24 }));

    renderPeoplePage();

    // The toolbar renders while the list loads, so wait for a row.
    expect(await screen.findByText("Ahmed Khan")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.peopleList.title })).toBeInTheDocument();
    expect(screen.getByText(strings.peopleList.count(2))).toBeInTheDocument();
    expect(screen.getByText("Jane Doe")).toBeInTheDocument();
    expect(screen.getAllByText(strings.person.credits(12)).length).toBeGreaterThan(0);
  });

  it("navigates to a person's page on click", async () => {
    peopleMock.mockResolvedValue(apiOk({ people: PEOPLE, total: PEOPLE.length, offset: 0, limit: 24 }));

    renderPeoplePage();

    const personButton = await screen.findByRole("button", { name: strings.detail.openPerson("Jane Doe") });
    fireEvent.click(personButton);
  });

  it("shows the empty state when there are no people", async () => {
    peopleMock.mockResolvedValue(apiOk({ people: [], total: 0, offset: 0, limit: 24 }));

    renderPeoplePage();

    expect(await screen.findByText(strings.peopleList.emptyTitle)).toBeInTheDocument();
    expect(screen.getByText(strings.peopleList.emptyBody)).toBeInTheDocument();
  });

  it("shows an error state with retry on failure", async () => {
    peopleMock.mockRejectedValue({ code: "internal", message: "database unavailable" });

    renderPeoplePage();

    expect(await screen.findByRole("alert")).toHaveTextContent(strings.error.generic);
    expect(screen.getByRole("button", { name: strings.error.retry })).toBeInTheDocument();
  });

  it("loads the next page of people when more exist", async () => {
    const page1 = Array.from({ length: 24 }, (_, i) => makePerson({ id: `p-${i}`, name: `Person ${i}` }));
    const page2 = [makePerson({ id: "p-last", name: "Last Person", credit_count: 1 })];
    peopleMock
      .mockResolvedValueOnce(apiOk({ people: page1, total: 25, offset: 0, limit: 24 }))
      .mockResolvedValueOnce(apiOk({ people: page2, total: 25, offset: 24, limit: 24 }));

    renderPeoplePage();

    const loadMore = await screen.findByRole("button", { name: strings.library.loadMore });
    fireEvent.click(loadMore);

    await vi.waitFor(() => {
      expect(screen.getByText("Last Person")).toBeInTheDocument();
    });
    // The header count reflects the total, not the loaded page size.
    expect(screen.getByText(strings.peopleList.count(25))).toBeInTheDocument();
  });

  it("hides the Load more button when the list fits one page", async () => {
    peopleMock.mockResolvedValue(apiOk({ people: PEOPLE, total: PEOPLE.length, offset: 0, limit: 24 }));

    renderPeoplePage();

    await screen.findByRole("heading", { name: strings.peopleList.title });
    expect(screen.queryByRole("button", { name: strings.library.loadMore })).not.toBeInTheDocument();
  });
  it("toggles a role filter into the request", async () => {
    peopleMock.mockResolvedValue(apiOk({ people: PEOPLE, total: PEOPLE.length, offset: 0, limit: 24 }));

    renderPeoplePage();
    await screen.findByText("Ahmed Khan");

    fireEvent.click(screen.getByRole("button", { name: strings.peopleList.roleActor }));

    await vi.waitFor(() => {
      expect(peopleMock).toHaveBeenLastCalledWith(
        expect.objectContaining({ role: "actor", offset: 0 }),
      );
    });
  });

  it("keeps the toolbar mounted while the list reloads", async () => {
    peopleMock.mockResolvedValue(apiOk({ people: PEOPLE, total: PEOPLE.length, offset: 0, limit: 24 }));

    renderPeoplePage();
    await screen.findByText("Ahmed Khan");

    // A reload (role change) must not tear down the toolbar's sort/view row.
    fireEvent.click(screen.getByRole("button", { name: strings.peopleList.roleDirector }));
    expect(screen.getByRole("button", { name: strings.library.sortBy })).toBeInTheDocument();
    expect(screen.getByRole("group", { name: strings.library.viewMode })).toBeInTheDocument();
  });
});
