import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";
import { RequestsPage } from "@/features/requests/RequestsPage";
import { strings } from "@/lib/strings";
import { parsePageParam } from "@/lib/search-serialization";
import type { components } from "@/types/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const mocks = createClientMocks(clientRef.current!);
const listMock = mocks("requests.list.get");
const deleteMock = mocks("requests.deleteById.delete");
const searchMock = mocks("requests.search.get");

type MediaRequest = components["schemas"]["MediaRequestResponse"];

function makeRequest(overrides: Partial<MediaRequest> = {}): MediaRequest {
  return {
    id: "req-1",
    source: "provider",
    title: "Inception",
    year: 2010,
    description: null,
    provider: "tmdb",
    provider_id: "tmdb-movie-27205",
    media_type: "movie",
    overview: "A thief who steals corporate secrets.",
    poster_url: null,
    runtime_minutes: 148,
    release_date: "2010-07-16",
    content_rating: "PG-13",
    vote_average: 8.8,
    vote_count: 100,
    note: "Please add this",
    status: "pending",
    created_at: 1_700_000_000,
    updated_at: 1_700_000_000,
    resolved_at: null,
    ...overrides,
  };
}

function page(items: MediaRequest[]) {
  return { items, total: items.length, page: 0, per_page: 20 };
}

function renderRequests(initialEntry = "/requests") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const requestsRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/requests",
    validateSearch: (search: Record<string, unknown>) => {
      return {
        tab: search.tab === "explore" ? "explore" : "mine",
        q: typeof search.q === "string" && search.q ? search.q : undefined,
        type:
          search.type === "movie" || search.type === "tv" || search.type === "all"
            ? search.type
            : undefined,
        page: parsePageParam(search.page),
      };
    },
    component: RequestsPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([requestsRoute])])]),
    history: createMemoryHistory({ initialEntries: [initialEntry] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  listMock.mockReset();
  deleteMock.mockReset();
  searchMock.mockReset();
  listMock.mockResolvedValue(apiOk(page([makeRequest()])));
  searchMock.mockResolvedValue(apiOk([]));
});

describe("RequestsPage", () => {
  it("switches between My requests and Explore", async () => {
    renderRequests();

    expect(await screen.findByText("Inception")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: strings.requests.tabs.explore }));

    expect(await screen.findByText(strings.requests.exploreIntroTitle)).toBeInTheDocument();
    expect(screen.queryByText("Inception")).not.toBeInTheDocument();
  });

  it("reads Explore query, type and page from the URL", async () => {
    renderRequests("/requests?tab=explore&q=Inception&type=tv&page=2");

    expect(await screen.findByLabelText(strings.requests.searchLabel)).toHaveValue(
      "Inception",
    );
    expect(
      screen.getByRole("button", { name: strings.requests.tvShows }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(searchMock).toHaveBeenCalledWith({ query: "Inception", media_type: "tv" });
  });

  it("shows the empty state when the user has no requests", async () => {
    listMock.mockResolvedValue(apiOk(page([])));
    renderRequests();

    expect(await screen.findByText(strings.requests.emptyTitle)).toBeInTheDocument();
    expect(screen.getAllByText(strings.requests.emptyBody).length).toBeGreaterThan(0);
  });

  it("renders provider and manual rows with status badges", async () => {
    listMock.mockResolvedValue(
      apiOk(
        page([
          makeRequest(),
          makeRequest({
            id: "req-2",
            source: "manual",
            title: "A rare film",
            description: "1999 director's cut",
            provider: null,
            provider_id: null,
            media_type: null,
            overview: null,
            note: null,
            status: "added",
            resolved_at: 1,
          }),
        ]),
      ),
    );
    renderRequests();

    expect(await screen.findByText("Inception")).toBeInTheDocument();
    expect(screen.getByText("A rare film")).toBeInTheDocument();
    expect(screen.getByText("1999 director's cut")).toBeInTheDocument();
    expect(screen.getByText(strings.requests.statusPending)).toBeInTheDocument();
    expect(screen.getByText(strings.requests.statusAdded)).toBeInTheDocument();
    expect(screen.getByText(strings.requests.sourceManual)).toBeInTheDocument();
  });

  it("shows one type badge per row and no provider badge", async () => {
    renderRequests();
    expect(await screen.findByText("Inception")).toBeInTheDocument();
    expect(screen.getByText(strings.requests.mediaTypeLabels.movie)).toBeInTheDocument();
    expect(screen.queryByText("TMDb")).not.toBeInTheDocument();
  });

  it("opens an owned request in the library", async () => {
    listMock.mockResolvedValue(
      apiOk(
        page([
          makeRequest({
            status: "exists",
            resolved_at: 1,
            existing_entity_id: "item-1",
          }),
        ]),
      ),
    );
    renderRequests();

    const link = await screen.findByRole("link", {
      name: strings.requests.openInLibrary,
    });
    expect(link).toHaveAttribute("href", "/item/item-1");
    expect(screen.getByText(strings.requests.statusExists)).toBeInTheDocument();
  });

  it("withdraws a pending request after confirmation", async () => {
    deleteMock.mockResolvedValue({ data: undefined, error: undefined, response: new Response() });
    renderRequests();

    fireEvent.click(await screen.findByRole("button", { name: strings.requests.withdraw }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(strings.requests.withdrawTitle)).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: strings.requests.withdraw }));

    await waitFor(() => expect(deleteMock).toHaveBeenCalledWith("req-1"));
  });
});
