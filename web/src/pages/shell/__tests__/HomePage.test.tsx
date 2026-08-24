import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

import { authSession } from "@/test/mocks/auth";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeItem, makeLibrary, makeMovieEntry, makeShow, makeTvEntry } from "@/test/factories";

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
  // Default admin session for every test; the standard-user test overrides it.
  // mockReturnValue (not Once): the page can re-render while its rows load, so
  // the override must survive more than one useCurrentUser call.
  vi.mocked(useCurrentUser).mockReturnValue(
    authSession({ username: "alice", display_name: "Alice" }) as never,
  );
});

describe("HomePage", () => {
  function seedContent() {
    const title = makeItem({ id: "i1", title: "The Silent Void", updated_at: 20 });
    listGetMock.mockResolvedValue(apiOk([LIBRARY]));
    // The recently-added feed is tagged entries; continue-watching stays flat.
    itemsGetMock.mockResolvedValue(apiOk({ items: [makeMovieEntry({ id: "i1", title: "The Silent Void", updated_at: 20 })], total: 1, offset: 0, limit: 8 }));
    continueWatchingMock.mockResolvedValue(apiOk([title]));
  }

  it("greets the signed-in user by display name", async () => {
    seedContent();

    renderHomePage();

    expect(await screen.findByRole("heading", { name: /Welcome back, Alice/ })).toBeInTheDocument();
  });

  it("renders the featured hero and the continue-watching and latest-additions rows", async () => {
    seedContent();

    renderHomePage();

    // The hero comes from the newest content, so it renders whenever the
    // library is populated — no dependence on favorites/watch history.
    expect(await screen.findByText("Featured")).toBeInTheDocument();
    expect(screen.getByText("Continue watching")).toBeInTheDocument();
    expect(screen.getByText("Latest additions")).toBeInTheDocument();
    expect((await screen.findAllByText("The Silent Void")).length).toBeGreaterThan(0);
  });

  it("features a whole TV show (not its episodes) in the hero and latest rows", async () => {
    listGetMock.mockResolvedValue(apiOk([LIBRARY]));
    // A TV library returns a `kind:"tv"` entry — a whole show with seasons.
    // Its episodes must never appear as separate hero/latest cards.
    itemsGetMock.mockResolvedValue(
      apiOk({
        items: [
          makeMovieEntry({ id: "movie-1", title: "A Movie", updated_at: 30 }),
          makeTvEntry({
            show: makeShow({ id: "show-1", title: "Ahmed's Series", updated_at: 40 }),
            seasons: [{ episodes: [makeItem({ id: "ep-1", title: "S01E01" })] }],
          }),
        ],
        total: 2,
        offset: 0,
        limit: 8,
      }),
    );
    continueWatchingMock.mockResolvedValue(apiOk([]));

    renderHomePage();

    // The whole show surfaces (in the hero and/or the latest row)…
    expect(await screen.findAllByText("Ahmed's Series")).not.toHaveLength(0);
    // …but its episode is never featured as a separate card.
    expect(screen.queryByText("S01E01")).not.toBeInTheDocument();
  });

  it("shows the admin empty state when there are no libraries", async () => {
    listGetMock.mockResolvedValue(apiOk([]));
    continueWatchingMock.mockResolvedValue(apiOk([]));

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
      }) as never,
    );
    listGetMock.mockResolvedValue(apiOk([]));
    continueWatchingMock.mockResolvedValue(apiOk([]));

    renderHomePage();

    expect(await screen.findByText(/When the server owner adds a library/i)).toBeInTheDocument();
    expect(screen.queryByText(/Add your first library/i)).not.toBeInTheDocument();
  });

  it("does not show the empty-state CTA while the rows are still loading", () => {
    // A never-resolving list keeps the query pending — the empty state must
    // not flash the setup CTA on a server that may already have content.
    listGetMock.mockReturnValue(new Promise(() => {}));
    continueWatchingMock.mockResolvedValue(apiOk([]));

    renderHomePage();

    expect(screen.queryByText(strings.home.emptyTitle)).not.toBeInTheDocument();
    expect(screen.queryByText(strings.home.emptyAction)).not.toBeInTheDocument();
  });

  it("does not show the empty-state CTA when the rows fail to load", async () => {
    listGetMock.mockRejectedValue({ code: "network", message: "offline" });
    continueWatchingMock.mockResolvedValue(apiOk([]));

    renderHomePage();

    expect(await screen.findByRole("heading", { name: /Welcome back, Alice/ })).toBeInTheDocument();
    expect(screen.queryByText(strings.home.emptyTitle)).not.toBeInTheDocument();
    expect(screen.queryByText(strings.home.emptyAction)).not.toBeInTheDocument();
  });
});
