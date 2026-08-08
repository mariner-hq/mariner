import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { HomePage } from "@/pages/shell/HomePage";
import { strings } from "@/lib/strings";

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
}));

vi.mock("@/lib/client", () => ({
  client: {
    libraries: {
      list: { get: vi.fn() },
      items: { get: vi.fn() },
    },
    playback: { continue_watching: { get: vi.fn() } },
    favorites: { list: { get: vi.fn() } },
  },
}));

import { client } from "@/lib/client";
import { apiOk } from "@/test/api";

const listGetMock = vi.mocked(client.libraries.list.get);
const itemsGetMock = vi.mocked(client.libraries.items.get);
const continueWatchingMock = vi.mocked(client.playback.continue_watching.get);
const favoritesMock = vi.mocked(client.favorites.list.get);

// No router needed for this page's assertions — navigation is a no-op here.
import type * as TanStackRouter from "@tanstack/react-router";

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => vi.fn() };
});

function renderHomePage() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <HomePage />
    </QueryClientProvider>,
  );
}

const LIBRARY = {
  id: "lib-1",
  name: "Movies",
  type: "movie",
  path: "/media/movies",
  last_scan_at: null,
  scan_status: "idle",
  item_count: 1,
  created_at: 0,
  updated_at: 0,
};

function item(id: string, title: string, updated_at: number) {
  return {
    id,
    library_id: "lib-1",
    path: "/media/movies/movie.mkv",
    title,
    updated_at,
    size: 1,
    mtime: 0,
    missing_since: null,
    created_at: 0,
    has_overrides: false,
    genres: [],
    cast: [],
    crew: [],
    favorited: false,
  };
}

const ADMIN = { id: "u1", username: "alice", display_name: "Alice", is_admin: true };

function adminUser() {
  return { data: ADMIN, error: undefined, isLoading: false } as never;
}

beforeEach(async () => {
  listGetMock.mockReset();
  itemsGetMock.mockReset();
  continueWatchingMock.mockReset();
  favoritesMock.mockReset();
  // Default admin session for every test; the standard-user test overrides it.
  // mockReturnValue (not Once): the page can re-render while its rows load, so
  // the override must survive more than one useCurrentUser call.
  const { useCurrentUser } = await import("@/hooks/use-auth");
  vi.mocked(useCurrentUser).mockReturnValue(adminUser());
});

describe("HomePage", () => {
  function seedContent() {
    const title = item("i1", "The Silent Void", 20);
    listGetMock.mockResolvedValue(apiOk([LIBRARY]));
    itemsGetMock.mockResolvedValue(apiOk({ items: [title], total: 1, offset: 0, limit: 8 }));
    continueWatchingMock.mockResolvedValue(apiOk([title]));
    favoritesMock.mockResolvedValue(apiOk({ items: [title], total: 1, offset: 0, limit: 20 }));
  }

  it("greets the signed-in user by display name", async () => {
    seedContent();

    renderHomePage();

    expect(await screen.findByText("Welcome, Alice")).toBeInTheDocument();
  });

  it("renders the continue-watching and latest-additions rows", async () => {
    seedContent();

    renderHomePage();

    expect(await screen.findByText("Continue watching")).toBeInTheDocument();
    expect(screen.getByText("Latest additions")).toBeInTheDocument();
    expect((await screen.findAllByText("The Silent Void")).length).toBeGreaterThan(0);
  });

  it("shows the admin empty state when there are no libraries", async () => {
    listGetMock.mockResolvedValue(apiOk([]));
    continueWatchingMock.mockResolvedValue(apiOk([]));
    favoritesMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20 }));

    renderHomePage();

    expect(await screen.findByText(/Your library is waiting/i)).toBeInTheDocument();
    expect(screen.getByText(/Add your first library/i)).toBeInTheDocument();
  });

  it("shows the standard-user empty state without an action", async () => {
    const { useCurrentUser } = await import("@/hooks/use-auth");
    vi.mocked(useCurrentUser).mockReturnValue({
      data: { id: "u2", username: "viewer", display_name: undefined, is_admin: false },
      error: undefined,
      isLoading: false,
    } as never);
    listGetMock.mockResolvedValue(apiOk([]));
    continueWatchingMock.mockResolvedValue(apiOk([]));
    favoritesMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20 }));

    renderHomePage();

    expect(await screen.findByText(/When the server owner adds a library/i)).toBeInTheDocument();
    expect(screen.queryByText(/Add your first library/i)).not.toBeInTheDocument();
  });

  it("does not show the empty-state CTA while the rows are still loading", () => {
    // A never-resolving list keeps the query pending — the empty state must
    // not flash the setup CTA on a server that may already have content.
    listGetMock.mockReturnValue(new Promise(() => {}));
    continueWatchingMock.mockResolvedValue(apiOk([]));
    favoritesMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20 }));

    renderHomePage();

    expect(screen.queryByText(strings.home.emptyTitle)).not.toBeInTheDocument();
    expect(screen.queryByText(strings.home.emptyAction)).not.toBeInTheDocument();
  });

  it("does not show the empty-state CTA when the rows fail to load", async () => {
    listGetMock.mockRejectedValue({ code: "network", message: "offline" });
    continueWatchingMock.mockResolvedValue(apiOk([]));
    favoritesMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20 }));

    renderHomePage();

    expect(await screen.findByText("Welcome, Alice")).toBeInTheDocument();
    expect(screen.queryByText(strings.home.emptyTitle)).not.toBeInTheDocument();
    expect(screen.queryByText(strings.home.emptyAction)).not.toBeInTheDocument();
  });
});
