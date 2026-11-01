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
import { AdminRequestsPage } from "@/pages/admin/AdminRequestsPage";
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
const listMock = mocks("requests.admin.list.get");
const resolveMock = mocks("requests.admin.resolve.post");

type AdminMediaRequest = components["schemas"]["AdminMediaRequestResponse"];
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
    existing_entity_id: null,
    ...overrides,
  };
}

function makeRow(overrides: Partial<AdminMediaRequest> = {}): AdminMediaRequest {
  return {
    request: makeRequest(),
    requested_by: "u-2",
    requester_username: "alice",
    requester_display_name: "Alice",
    ...overrides,
  };
}

function renderAdminRequests(initialEntry = "/admin/requests") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const requestsRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/requests",
    validateSearch: (search: Record<string, unknown>) => {
      return {
        filter:
          search.filter === "pending" ||
          search.filter === "added" ||
          search.filter === "declined" ||
          search.filter === "exists"
            ? search.filter
            : "all",
        page: parsePageParam(search.page),
      };
    },
    component: AdminRequestsPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([requestsRoute])])]),
    history: createMemoryHistory({ initialEntries: [initialEntry] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

function listPage(items: AdminMediaRequest[], pendingCount = items.filter((i) => i.request.status === "pending").length) {
  return {
    items,
    total: items.length,
    page: 0,
    per_page: 20,
    pending_count: pendingCount,
  };
}

beforeEach(() => {
  listMock.mockReset();
  resolveMock.mockReset();
  listMock.mockResolvedValue(apiOk(listPage([makeRow()])));
});

describe("AdminRequestsPage", () => {
  it("renders a provider request with its requester and actions", async () => {
    renderAdminRequests();

    expect(await screen.findByText("Inception")).toBeInTheDocument();
    expect(screen.getByText("Alice")).toHaveAttribute("title", "@alice");
    expect(screen.getByRole("button", { name: strings.admin.requests.markAdded })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.requests.markExists })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.requests.decline })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: strings.admin.requests.findInLibrary })).toBeInTheDocument();
  });

  it("resolves a request as added", async () => {
    resolveMock.mockResolvedValue(apiOk(makeRequest({ status: "added", resolved_at: 1 })));
    renderAdminRequests();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.requests.markAdded }));

    await waitFor(() =>
      expect(resolveMock).toHaveBeenCalledWith("req-1", { action: "added" }),
    );
  });

  it("renders the manual fallback row without provider fields", async () => {
    listMock.mockResolvedValue(
      apiOk(
        listPage([
          makeRow({
            request: makeRequest({
              source: "manual",
              title: "A rare film",
              description: "1999 director's cut",
              provider: null,
              provider_id: null,
              media_type: null,
              overview: null,
              poster_url: null,
              note: null,
            }),
          }),
        ]),
      ),
    );
    renderAdminRequests();

    expect(await screen.findByText("A rare film")).toBeInTheDocument();
    expect(screen.getByText("1999 director's cut")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.requests.manual)).toBeInTheDocument();
  });

  it("confirms a decline before resolving", async () => {
    resolveMock.mockResolvedValue(apiOk(makeRequest({ status: "declined", resolved_at: 1 })));
    renderAdminRequests();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.requests.decline }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(strings.admin.requests.declineTitle)).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.requests.decline }));

    await waitFor(() =>
      expect(resolveMock).toHaveBeenCalledWith("req-1", { action: "declined" }),
    );
  });

  it("falls back to the last valid page when a resolve shrinks the list", async () => {
    const rows = Array.from({ length: 21 }, (_, index) =>
      makeRow({ request: makeRequest({ id: `req-${index}`, title: `Title ${index}` }) }),
    );
    let resolved = false;
    listMock.mockImplementation(({ page }: { page: number }) => {
      const total = resolved ? 20 : 21;
      const items = resolved
        ? page === 0
          ? rows.slice(0, 20)
          : []
        : page === 0
          ? rows.slice(0, 20)
          : rows.slice(20);
      return apiOk({ items, total, page, per_page: 20, pending_count: total });
    });
    resolveMock.mockImplementation(async () => {
      resolved = true;
      return apiOk(makeRequest({ status: "added", resolved_at: 1 }));
    });

    renderAdminRequests();
    await screen.findByText("Title 0");
    fireEvent.click(screen.getByRole("button", { name: strings.common.pagination.next }));
    await screen.findByText("Title 20");
    fireEvent.click(screen.getByRole("button", { name: strings.admin.requests.markAdded }));

    await waitFor(() => expect(screen.getByText("Title 0")).toBeInTheDocument());
    expect(screen.queryByText(strings.admin.requests.emptyFilter)).not.toBeInTheDocument();
  });

  it("shows the per-filter empty state", async () => {
    listMock.mockResolvedValue(apiOk(listPage([], 0)));
    renderAdminRequests("/admin/requests?filter=pending");

    expect(await screen.findByText(strings.admin.requests.emptyFilter)).toBeInTheDocument();
  });
});
