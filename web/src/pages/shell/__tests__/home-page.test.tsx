import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

import { authSession } from "@/test/mocks/auth";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeItem, makeLibrary } from "@/test/factories";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { HomePage } from "@/pages/shell/HomePage";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";

const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("libraries.list.get");
const itemsGetMock = mocks("libraries.items.get");
const continueWatchingMock = mocks("playback.continue_watching.get");
const favoritesMock = mocks("favorites.list.get");

import { useCurrentUser } from "@/hooks/use-auth";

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

const LIBRARY = makeLibrary({ item_count: 1 });

beforeEach(() => {
  listGetMock.mockReset();
  itemsGetMock.mockReset();
  continueWatchingMock.mockReset();
  favoritesMock.mockReset();
  // Default admin session for every test; the standard-user test overrides it.
  // mockReturnValue (not Once): the page can re-render while its rows load, so
  // the override must survive more than one useCurrentUser call.
  vi.mocked(useCurrentUser).mockReturnValue(
    authSession({ username: "alice", display_name: "Alice" }) as unknown as ReturnType<typeof useCurrentUser>,
  );
});

describe("HomePage", () => {
  function seedContent() {
    const title = makeItem({ id: "i1", title: "The Silent Void", updated_at: 20 });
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
    vi.mocked(useCurrentUser).mockReturnValue(
      authSession({
        id: "u2",
        username: "viewer",
        display_name: undefined,
        is_admin: false,
      }) as unknown as ReturnType<typeof useCurrentUser>,
    );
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
