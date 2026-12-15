import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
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

const homeGetMock = mocks("home.list.get");

import { useCurrentUser } from "@/hooks/use-auth";

// The page navigates through the router hooks; the spy lets routing asserts read
// the exact `{ to, params }` a card produced.
import type * as TanStackRouter from "@tanstack/react-router";

const { navigateRef } = vi.hoisted(() => ({ navigateRef: { current: vi.fn() } }));

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => navigateRef.current };
});

const { setPlaybackLaunchMock } = vi.hoisted(() => ({
  setPlaybackLaunchMock: vi.fn(),
}));

vi.mock("@/features/player/lib/playback-launch", () => ({
  setPlaybackLaunch: setPlaybackLaunchMock,
}));

function renderHomePage() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <HomePage />
    </QueryClientProvider>,
  );
}

/** `useCurrentUser` is mocked with `vi.fn()`; this is the one place that adapts
 *  the minimal session fixture to its query-result return type. */
function signInAs(overrides: Parameters<typeof authSession>[0]) {
  vi.mocked(useCurrentUser).mockReturnValue(authSession(overrides) as never);
}

const LIBRARY = makeLibrary({ name: "Movies", item_count: 1 });

/** The home page renders from ONE `/home` feed response — the server decides
 *  presentability per section; fixtures carry art like enriched content. */
function seedFeed(payload: Record<string, unknown>) {
  homeGetMock.mockResolvedValue(apiOk({ up_next: [], ...payload }));
}

function movieEntry(title: string, overrides: Record<string, unknown> = {}) {
  return makeMovieEntry({
    title,
    updated_at: 20,
    poster_url: "https://art.example/poster.jpg",
    backdrop_url: "https://art.example/backdrop.jpg",
    ...overrides,
  });
}

beforeEach(() => {
  homeGetMock.mockReset();
  navigateRef.current.mockReset();
  setPlaybackLaunchMock.mockReset();
  // Default admin session for every test; the standard-user test overrides it.
  signInAs({ username: "alice", display_name: "Alice" });
});

describe("HomePage", () => {
  it("promotes one daily pick and keeps every other title discoverable", async () => {
    seedFeed({
      libraries: [LIBRARY],
      featured: [movieEntry("North", { id: "north" }), movieEntry("South", { id: "south" })],
      continue_watching: [],
      favorites: [],
      recently_added: [],
    });
    renderHomePage();
    const hero = await screen.findByRole("heading", { level: 2, name: /^(North|South)$/ });
    expect(screen.getAllByText(strings.home.featured)).toHaveLength(1);
    expect(screen.getAllByText(hero.textContent ?? "")).toHaveLength(1);
    expect(screen.getByText(strings.home.moreToDiscover)).toBeInTheDocument();
    expect(screen.getAllByText(hero.textContent === "North" ? "South" : "North").length).toBeGreaterThan(0);
  });

  function seedContent() {
    seedFeed({
      libraries: [LIBRARY],
      featured: [movieEntry("Example Title")],
      continue_watching: [makeItem({ id: "i1", title: "Example Title", updated_at: 20 })],
      favorites: [],
      recently_added: [
        { library: LIBRARY, recently_added: [movieEntry("Example Title")] },
      ],
    });
  }

  it("renders the featured hero, continue-watching, and a per-library recently-added row", async () => {
    seedContent();

    renderHomePage();

    expect(await screen.findByText("Featured")).toBeInTheDocument();
    expect(screen.getByText("Continue watching")).toBeInTheDocument();
    expect(screen.getByText("Movies")).toBeInTheDocument();
    expect((await screen.findAllByText("Example Title")).length).toBeGreaterThan(0);
    // A single request fed every section.
    expect(homeGetMock).toHaveBeenCalledTimes(1);
  });

  it("shows the favorites rail when the feed has favorites", async () => {
    seedContent();
    homeGetMock.mockResolvedValue(
      apiOk({
        libraries: [LIBRARY],
        featured: [],
        continue_watching: [],
        favorites: [makeItem({ id: "fav-1", title: "Example Title" })],
        up_next: [],
        recently_added: [],
      }),
    );

    renderHomePage();

    // The rail is additive — it only renders when there is something to show.
    expect(await screen.findByText("My favorites")).toBeInTheDocument();
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
  });

  it("renders the up-next rail under continue watching, with show context", async () => {
    homeGetMock.mockResolvedValue(
      apiOk({
        libraries: [LIBRARY],
        featured: [],
        continue_watching: [
          makeItem({ id: "lead", title: "Lead Episode", position_seconds: 30, duration_seconds: 60 }),
          makeItem({ id: "cw-1", title: "Mid Episode", updated_at: 20 }),
        ],
        up_next: [
          makeItem({
            id: "next-1",
            title: "Breakage",
            episode_number: 5,
            season_number: 2,
            show_title: "Example Title",
          }),
        ],
        favorites: [],
        recently_added: [],
      }),
    );

    renderHomePage();

    expect(await screen.findByRole("heading", { name: strings.home.continueWatching })).toBeInTheDocument();
    expect(screen.getByText(strings.home.upNext)).toBeInTheDocument();
    expect(screen.getAllByText("Breakage").length).toBeGreaterThan(0);
    expect(screen.getByText("Example Title · S2E5")).toBeInTheDocument();
    // Up next sits between continue watching and favorites.
    const headings = screen
      .getAllByRole("heading")
      .map((heading) => heading.textContent);
    expect(headings.indexOf(strings.home.continueWatching)).toBeLessThan(
      headings.indexOf(strings.home.upNext),
    );
  });

  it("renders no up-next rail when the feed carries none", async () => {
    seedContent();

    renderHomePage();

    expect(await screen.findByText(strings.home.continueWatching)).toBeInTheDocument();
    expect(screen.queryByText(strings.home.upNext)).not.toBeInTheDocument();
  });

  it("keeps the page when up next is the only populated rail", async () => {
    // Every curated row is empty except up next: the role-aware empty state must
    // not replace a page that has something to watch next.
    homeGetMock.mockResolvedValue(
      apiOk({
        libraries: [LIBRARY],
        featured: [],
        continue_watching: [],
        up_next: [
          makeItem({
            id: "next-1",
            title: "Breakage",
            episode_number: 5,
            season_number: 2,
            show_title: "Example Title",
          }),
        ],
        favorites: [],
        recently_added: [],
      }),
    );

    renderHomePage();

    expect(await screen.findByText(strings.home.upNext)).toBeInTheDocument();
    expect(screen.queryByText(strings.home.emptyTitle)).not.toBeInTheDocument();
  });

  it("routes an up-next card to details and its play button to the player without a resume position", async () => {
    seedFeed({
      libraries: [LIBRARY],
      featured: [],
      continue_watching: [],
      up_next: [
        makeItem({
          id: "next-1",
          title: "Breakage",
          episode_number: 5,
          season_number: 2,
          show_title: "Example Title",
        }),
      ],
      favorites: [],
      recently_added: [],
    });

    renderHomePage();

    fireEvent.click(
      await screen.findByRole("button", { name: strings.home.openTrackDetails("Breakage") }),
    );
    expect(navigateRef.current).toHaveBeenCalledWith({
      to: "/item/$id",
      params: { id: "next-1" },
    });

    fireEvent.click(screen.getByRole("button", { name: strings.detail.play }));
    expect(navigateRef.current).toHaveBeenCalledWith({
      to: "/player/$id",
      params: { id: "next-1" },
    });
    // Nothing is saved for an unwatched episode — the player starts fresh instead
    // of being handed a resume position from another rail.
    expect(setPlaybackLaunchMock).not.toHaveBeenCalled();
  });

  it("hands the continue-watching position to the player when its card is played", async () => {
    seedFeed({
      libraries: [LIBRARY],
      featured: [],
      continue_watching: [
        makeItem({
          id: "cw-1",
          title: "Mid Episode",
          position_seconds: 300,
          duration_seconds: 1000,
        }),
      ],
      up_next: [],
      favorites: [],
      recently_added: [],
    });

    renderHomePage();

    fireEvent.click(await screen.findByRole("button", { name: strings.home.resume }));
    expect(setPlaybackLaunchMock).toHaveBeenCalledWith("cw-1", 300, 1000);
  });

  it("renders every library's recently-added row — one row per library", async () => {
    const movies = makeLibrary({ id: "lib-movies", name: "Movies", item_count: 1 });
    const tv = makeLibrary({ id: "lib-series", name: "Series", item_count: 1 });
    homeGetMock.mockResolvedValue(
      apiOk({
        libraries: [movies, tv],
        featured: [],
        continue_watching: [],
        up_next: [],
        favorites: [],
        recently_added: [
          { library: movies, recently_added: [movieEntry("A Movie")] },
          { library: tv, recently_added: [movieEntry("A Show")] },
        ],
      }),
    );

    renderHomePage();

    expect(await screen.findByText("Movies")).toBeInTheDocument();
    expect(screen.getByText("Series")).toBeInTheDocument();
    // Each card renders its title twice (hover overlay + meta line below).
    expect(screen.getAllByText("A Movie").length).toBeGreaterThan(0);
    expect(screen.getAllByText("A Show").length).toBeGreaterThan(0);
  });

  it("features a whole TV show (not its episodes) in the hero", async () => {
    homeGetMock.mockResolvedValue(
      apiOk({
        libraries: [LIBRARY],
        // A TV library entry is a whole show with seasons — the hero shows the
        // show itself, never one of its episodes.
        featured: [
          makeTvEntry({
            show: makeShow({
              id: "show-1",
              title: "Example Title",
              updated_at: 40,
              poster_url: "https://art.example/show-1-poster.jpg",
              backdrop_url: "https://art.example/show-1-backdrop.jpg",
            }),
            seasons: [{ episodes: [makeItem({ id: "ep-1", title: "S01E01" })] }],
          }),
        ],
        continue_watching: [],
        favorites: [],
        up_next: [],
        recently_added: [],
      }),
    );

    renderHomePage();

    expect(await screen.findByRole("heading", { name: "Example Title" })).toBeInTheDocument();
    expect(screen.queryByText("S01E01")).not.toBeInTheDocument();
  });

  it("shows the admin empty state when there are no libraries", async () => {
    seedFeed({ libraries: [], featured: [], continue_watching: [], favorites: [], recently_added: [] });

    renderHomePage();

    expect(await screen.findByText(/Your library is waiting/i)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.home.emptyAction }));
    expect(navigateRef.current).toHaveBeenCalledWith({ to: "/admin/libraries" });
  });

  it("shows the standard-user empty state without an action", async () => {
    signInAs({
      id: "u2",
      username: "viewer",
      display_name: undefined,
      is_admin: false,
    });
    seedFeed({ libraries: [], featured: [], continue_watching: [], favorites: [], recently_added: [] });

    renderHomePage();

    expect(await screen.findByText(/When the server owner adds a library/i)).toBeInTheDocument();
    expect(screen.queryByText(/Add your first library/i)).not.toBeInTheDocument();
  });

  it("shows the admin no-artwork state with health and provider settings links", async () => {
    seedFeed({
      libraries: [makeLibrary({ name: "Movies", item_count: 2 })],
      featured: [],
      continue_watching: [],
      favorites: [],
      recently_added: [],
    });

    renderHomePage();

    expect(await screen.findByText(strings.home.emptyNoArtTitle)).toBeInTheDocument();
    expect(screen.getByText(strings.home.emptyNoArtManageBody)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.home.emptyNoArtHealth }));
    expect(navigateRef.current).toHaveBeenCalledWith({ to: "/admin/health" });

    fireEvent.click(screen.getByRole("button", { name: strings.home.emptyNoArtProviders }));
    expect(navigateRef.current).toHaveBeenCalledWith({ to: "/admin/settings" });
  });

  it("shows the standard-user no-artwork state and asks them to contact their admin", async () => {
    signInAs({
      id: "u2",
      username: "viewer",
      display_name: undefined,
      is_admin: false,
    });
    seedFeed({
      libraries: [makeLibrary({ name: "Movies", item_count: 2 })],
      featured: [],
      continue_watching: [],
      favorites: [],
      recently_added: [],
    });

    renderHomePage();

    expect(await screen.findByText(strings.home.emptyNoArtTitle)).toBeInTheDocument();
    expect(screen.getByText(strings.home.emptyNoArtViewerBody)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.home.emptyNoArtHealth })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.home.emptyNoArtProviders })).not.toBeInTheDocument();
  });

  it("does not show the empty-state CTA while the feed is still loading", () => {
    // A never-resolving feed keeps the query pending — the empty state must not
    // flash the setup CTA on a server that may already have content.
    homeGetMock.mockReturnValue(new Promise(() => {}));

    renderHomePage();

    expect(screen.queryByText(strings.home.emptyTitle)).not.toBeInTheDocument();
    expect(screen.queryByText(strings.home.emptyAction)).not.toBeInTheDocument();
  });

  it("does not show the empty-state CTA when the feed fails to load", async () => {
    homeGetMock.mockRejectedValue({ code: "network", message: "offline" });

    renderHomePage();

    // The failed feed renders the inline error banner (with retry), never the
    // "set up a library" empty state.
    expect(await screen.findByText(strings.error.generic)).toBeInTheDocument();
    expect(screen.queryByText(strings.home.emptyTitle)).not.toBeInTheDocument();
    expect(screen.queryByText(strings.home.emptyAction)).not.toBeInTheDocument();
  });
});
