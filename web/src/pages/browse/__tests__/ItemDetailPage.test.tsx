import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { MusicPlaybackContext } from "@/features/player/hooks/use-music-playback";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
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
import { ItemDetailPage } from "../ItemDetailPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { makeItem, makeLibrary, makeMovieEntry, makeMusicEntry, makeTvEntry, makeUser } from "@/test/factories";
import { makeImageVariant } from "@/test/factories/image-variant";
import { homeKeys, itemKeys, libraryKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";
import { snapshot } from "@/features/player/__tests__/playback-snapshot";

const resolve = createClientMocks(clientRef.current!);
const itemGetMock = resolve("items.getById.get");
const favoritePutMock = resolve("favorites.update.put");
const favoriteDeleteMock = resolve("favorites.deleteById.delete");
const technicalInfoMock = resolve("items.technical_info.get");
const relatedMock = resolve("items.related.get");
const imagesGetMock = resolve("items.images.get");
const metadataGetMock = resolve("metadata.items.metadata.get");
const authMeMock = resolve("auth.me.get");
const libraryGetMock = resolve("libraries.getById.get");
const providersGetMock = resolve("admin.metadata.providers.get");

/** Silences the harness's "no notFoundComponent" warning when a test
 *  navigates to a route that isn't in the mini route tree. */
const NotFoundStub = () => null;

beforeEach(() => {
  itemGetMock.mockReset();
  favoritePutMock.mockReset();
  favoriteDeleteMock.mockReset();
  technicalInfoMock.mockReset();
  relatedMock.mockReset();
  imagesGetMock.mockReset();
  metadataGetMock.mockReset();
  authMeMock.mockReset();
  libraryGetMock.mockReset();
  providersGetMock.mockReset();
  libraryGetMock.mockResolvedValue(apiOk(makeLibrary({ id: "lib-1", type: "movie" })));
  providersGetMock.mockResolvedValue(
    apiOk({ names: ["TMDb"], defaults: { movie: "TMDb", tv: null } }),
  );
  // Defaults: an admin session (art curation is admin-only) and an unprobed
  // item (no technical block) with no related items.
  authMeMock.mockResolvedValue(apiOk(makeUser({ is_admin: true })));
  technicalInfoMock.mockResolvedValue(apiOk({ probe_state: "pending", probe_attempts: 0, summary: null, audio_tracks: [], subtitle_tracks: [] }));
  relatedMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20 }));
});

// Mirrors the app's route nesting (router.ts): auth-guard → shell → item/$id,
// so the page's `useParams({ from: "/auth-guard/shell/item/$id" })` resolves.
function renderItemDetailPage(id = "item-1", cache?: QueryClient, play?: () => void) {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const itemRoute = createRoute({ getParentRoute: () => shellRoute, path: "/item/$id", component: ItemDetailPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([itemRoute])])]),
    history: createMemoryHistory({ initialEntries: [`/item/${id}`] }),
    defaultNotFoundComponent: NotFoundStub,
  });
  const view = cache
    ? render(<QueryClientProvider client={cache}>
        <MusicPlaybackContext.Provider value={play ? { play, activeId: null, playing: false, toggle: vi.fn() } : null}>
          <RouterProvider router={router} />
        </MusicPlaybackContext.Provider>
      </QueryClientProvider>)
    : renderWithProvider(<RouterProvider router={router} />);
  return { ...view, router };
}

describe("ItemDetailPage", () => {
  it("resumes a directly opened track after a partial save without visiting Home", async () => {
    const cache = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const id = "track-1";
    const play = vi.fn();
    authMeMock.mockResolvedValue(apiOk(makeUser({ id: "viewer" })));
    const library = makeLibrary({ id: "lib-1", type: "music" });
    cache.setQueryData(libraryKeys.detail(library.id), library);
    libraryGetMock.mockResolvedValue(apiOk(library));
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id, library_id: "lib-1" })));
    renderItemDetailPage(id, cache, play);
    fireEvent.click(await screen.findByRole("button", { name: strings.detail.play }));
    expect(play).toHaveBeenCalledWith([id], 0, false);
    act(() => {
      cache.setQueryData(itemKeys.playback(id, "viewer"), snapshot({
        media_item_id: id, completed: false, position_seconds: 45, duration_seconds: 100, updated_at: 1,
      }, 1));
    });
    fireEvent.click(await screen.findByRole("button", { name: strings.detail.resume }));
    expect(play).toHaveBeenLastCalledWith([id], 0, true);
    expect(cache.getQueryData(homeKeys.feed)).toBeUndefined();
  });

  it.each([1, 3])("uses revision 2 from detail over older cache but yields to newer reset at cache revision %i", async revision => {
    const cache = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const id = "item-1";
    cache.setQueryData(itemKeys.playback(id, "viewer"), snapshot(null, revision));
    const partial = { media_item_id: id, completed: false, position_seconds: 45, duration_seconds: 100, updated_at: 1 };
    authMeMock.mockResolvedValue(apiOk(makeUser({ id: "viewer" })));
    itemGetMock.mockResolvedValue(apiOk({ ...makeItem({ id }), watched: { eligible: true, snapshot: snapshot(partial, 2) } }));
    renderItemDetailPage(id, cache);
    await screen.findByRole("button", { name: strings.itemActions.markWatched });
    expect(await screen.findByRole("button", { name: revision < 2 ? strings.detail.resume : strings.detail.play })).toBeEnabled();
  });

  it("clears a warm Home resume hint on watched and reset without fetching or launching", async () => {
    const cache = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const id = "item-1";
    const partial = { media_item_id: id, completed: false, position_seconds: 45, duration_seconds: 100, updated_at: 1 };
    const feed = { continue_watching: [makeItem({ id, position_seconds: 45, duration_seconds: 100 })] };
    const loadHome = vi.fn(async () => feed);
    await cache.fetchQuery({ queryKey: homeKeys.feed, queryFn: loadHome });
    const read = resolve("playback.items.playback_sync.get").mockReset();
    const launch = resolve("playback.items.playback_sync.post").mockReset();
    const put = resolve("playback.items.playback_sync.put").mockReset()
      .mockResolvedValueOnce(apiOk({ ...snapshot({ ...partial, completed: true, position_seconds: 100 }, 2), outcome: "applied" }))
      .mockResolvedValueOnce(apiOk({ ...snapshot(null, 3), outcome: "applied" }));
    authMeMock.mockResolvedValue(apiOk(makeUser({ id: "viewer" })));
    itemGetMock.mockResolvedValue(apiOk({ ...makeItem({ id }), watched: { eligible: true, snapshot: snapshot(partial, 1) } }));
    cache.setQueryData(itemKeys.playback(id, "other"), { ...snapshot(null, 9), viewer_id: "other" });
    const { router } = renderItemDetailPage(id, cache);
    const button = (name: string) => screen.findByRole("button", { name });
    expect(await button(strings.detail.resume)).toBeEnabled();
    fireEvent.click(await button(strings.itemActions.markWatched));
    const reset = await button(strings.itemActions.markUnwatched);
    expect(await button(strings.detail.play)).toBeEnabled();
    fireEvent.click(reset);
    await button(strings.itemActions.markWatched);
    expect(await button(strings.detail.play)).toBeEnabled();
    expect(screen.queryByRole("button", { name: strings.detail.resume })).toBeNull();
    expect(cache.getQueryData(itemKeys.playback(id, "viewer"))).toMatchObject({ revision: 3, state: null });
    expect(cache.getQueryData(homeKeys.feed)).toEqual(feed);
    expect(loadHome).toHaveBeenCalledOnce();
    expect(itemGetMock).toHaveBeenCalledOnce();
    expect(read).not.toHaveBeenCalled();
    expect(launch).not.toHaveBeenCalled();
    expect(put).toHaveBeenCalledTimes(2);
    expect(router.state.location.href).toBe("/item/item-1");
  });

  it("renders watched status directly from a cold detail without library or playback reads", async () => {
    authMeMock.mockResolvedValue(apiOk(makeUser({ id: "viewer" })));
    libraryGetMock.mockReturnValue(new Promise(() => {}));
    const read = resolve("playback.items.playback_sync.get");
    read.mockReset().mockReturnValue(new Promise(() => {}));
    const launch = resolve("playback.items.playback_sync.post");
    launch.mockReset();
    itemGetMock.mockResolvedValue(apiOk({ ...makeItem({ id: "item-1" }), watched: {
      eligible: true, snapshot: snapshot({ media_item_id: "item-1", completed: true, position_seconds: 0, duration_seconds: 0, updated_at: 1 }),
    } }));
    renderItemDetailPage();
    expect(await screen.findByRole("button", { name: strings.itemActions.markUnwatched })).toBeEnabled();
    expect(itemGetMock).toHaveBeenCalledOnce();
    expect(read).not.toHaveBeenCalled();
    expect(launch).not.toHaveBeenCalled();
  });

  it("shows a loading skeleton while the item fetch is in flight", async () => {
    itemGetMock.mockReturnValue(new Promise(() => {}));

    renderItemDetailPage();

    await vi.waitFor(() => {
      expect(document.querySelectorAll(".animate-pulse").length).toBeGreaterThan(0);
    });
  });

  it("offers add-to-collection for a movie", async () => {
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Example Title", season_id: null })));

    renderItemDetailPage();

    expect(await screen.findByRole("button", { name: strings.collections.addToCollection })).toBeInTheDocument();
  });

  it("opens the player by item id when clicking Resume", async () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(homeKeys.feed, { continue_watching: [
      makeItem({ id: "item-1", position_seconds: 754, duration_seconds: 2_590 }),
    ] });
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Example Title", season_id: null })));

    const rootRoute = createRootRoute({ component: Outlet });
    const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
    const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
    const itemRoute = createRoute({ getParentRoute: () => shellRoute, path: "/item/$id", component: ItemDetailPage });
    const router = createRouter({
      routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([itemRoute])])]),
      history: createMemoryHistory({ initialEntries: ["/item/item-1"] }),
      defaultNotFoundComponent: NotFoundStub,
    });
    render(
      <QueryClientProvider client={queryClient}>
        <RouterProvider router={router} />
      </QueryClientProvider>,
    );

    const resumeButton = await screen.findByRole("button", { name: strings.detail.resume });
    fireEvent.click(resumeButton);

    await vi.waitFor(() => expect(router.state.location.href).toBe("/player/item-1"));
  });

  it("hides add-to-collection for episodes", async () => {
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "An Episode", season_id: "season-1" })));

    renderItemDetailPage();

    await vi.waitFor(() => {
      expect(screen.queryByRole("button", { name: strings.collections.addToCollection })).not.toBeInTheDocument();
    });
  });

  it("shows the pending-review badge for an ambiguous match", async () => {
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Example Title", needs_review: true })));

    renderItemDetailPage();

    expect(await screen.findByText(strings.detail.needsReviewBadge)).toBeInTheDocument();
  });

  it("hides the pending-review badge for a confident match", async () => {
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Example Title", needs_review: false })));

    renderItemDetailPage();

    await screen.findByText("Example Title");
    expect(screen.queryByText(strings.detail.needsReviewBadge)).not.toBeInTheDocument();
  });

  it("opens the metadata editor from the hero actions row for admins", async () => {
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Example Title", season_id: null })));
    metadataGetMock.mockResolvedValue(apiOk({ overrides: [] }));

    renderItemDetailPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.detail.editMetadata }));

    expect(
      await screen.findByRole("dialog", { name: strings.detail.editMetadata }),
    ).toBeInTheDocument();
  });

  it("opens the admin metadata fix dialog from the hero actions row", async () => {
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Example Title", season_id: null })));

    renderItemDetailPage();

    fireEvent.click(
      await screen.findByRole("button", { name: strings.admin.healthReal.fixMetadata }),
    );
    expect(
      await screen.findByRole("dialog", { name: strings.admin.healthReal.fixMetadata }),
    ).toBeInTheDocument();
  });

  it("hides the metadata fix action for episodes", async () => {
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "An Episode", season_id: "season-1" })));

    renderItemDetailPage();

    // The fix button is movie-only. Wait for a library-dependent action first
    // so this proves the guard, not merely that the library query is pending.
    expect(
      await screen.findByRole("button", { name: strings.subtitles.heading }),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: strings.admin.healthReal.fixMetadata }),
    ).not.toBeInTheDocument();
  });

  it("hides the metadata editor for non-admins", async () => {
    authMeMock.mockResolvedValue(apiOk(makeUser({ is_admin: false })));
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Example Title", season_id: null })));

    renderItemDetailPage();

    await screen.findByText("Example Title");
    expect(
      screen.queryByRole("button", { name: strings.detail.editMetadata }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: strings.admin.healthReal.fixMetadata }),
    ).not.toBeInTheDocument();
  });

  it("opens the art picker from the hero actions row", async () => {
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Example Title", season_id: null })));
    // The picker only fetches once open.
    imagesGetMock.mockResolvedValue(apiOk([makeImageVariant({ id: "p1", kind: "poster", selected: true })]));

    renderItemDetailPage();

    expect(imagesGetMock).not.toHaveBeenCalled();

    const artButton = await screen.findByRole("button", { name: strings.detail.artPickerButton });
    fireEvent.click(artButton);

    expect(await screen.findByRole("heading", { name: strings.detail.artPickerTitle })).toBeInTheDocument();
    expect(await screen.findByText(strings.detail.artPickerPosters)).toBeInTheDocument();
    expect(imagesGetMock).toHaveBeenCalledWith("item-1");
  });

  it("hides the art picker for non-admins", async () => {
    authMeMock.mockResolvedValue(apiOk(makeUser({ is_admin: false })));
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Example Title", season_id: null })));

    renderItemDetailPage();

    await screen.findByText("Example Title");
    expect(
      screen.queryByRole("button", { name: strings.detail.artPickerButton }),
    ).not.toBeInTheDocument();
  });

  it("shows the not-found state when the item is missing", async () => {
    itemGetMock.mockRejectedValue({ code: "not_found", message: "Not found" });

    renderItemDetailPage("missing-item");

    expect(await screen.findByText(strings.detail.notFound)).toBeInTheDocument();
  });

  it("renders item data from the hook", async () => {
    const item = makeItem({
      id: "item-1",
      title: "Test Movie",
      year: 2024,
      runtime: 120,
      content_rating: "PG-13",
      overview: "A test overview.",
      genres: [
        { id: "g-1", key: "action", name: "Action" },
        { id: "g-2", key: "drama", name: "Drama" },
      ],
      cast: [
        { id: "c-1", person_id: "p-1", name: "Actor One", character_name: "Hero", billing_order: 1, headshot_url: null },
      ],
      crew: [
        { id: "cr-1", person_id: "p-2", name: "Director One", job: "Director", headshot_url: null },
      ],
    });
    itemGetMock.mockResolvedValue(apiOk(item));

    renderItemDetailPage();

    expect(await screen.findByRole("heading", { name: "Test Movie" })).toBeInTheDocument();
    expect(screen.getByText("A test overview.")).toBeInTheDocument();
    expect(screen.getByText("Action")).toBeInTheDocument();
    expect(screen.getByText("Drama")).toBeInTheDocument();
    expect(screen.getByText("Actor One")).toBeInTheDocument();
    expect(screen.getByText("Hero")).toBeInTheDocument();
    expect(screen.getByText("Director One")).toBeInTheDocument();
  });

  it("renders overview, cast, crew, and metadata sidebar sections", async () => {
    const item = makeItem({
      id: "item-1",
      overview: "Overview text.",
      cast: [{ id: "c-1", person_id: "p-1", name: "Actor One", character_name: "Role", billing_order: 1, headshot_url: null }],
      crew: [{ id: "cr-1", person_id: "p-2", name: "Crew One", job: "Writer", headshot_url: null }],
      year: 2023,
      runtime: 90,
    });
    itemGetMock.mockResolvedValue(apiOk(item));
    technicalInfoMock.mockResolvedValue(
      apiOk({
        summary: {
          container: "mkv",
          video_codec: "h264",
          audio_codec: "aac",
          resolution_width: 1920,
          resolution_height: 1080,
          duration_seconds: 5400,
          created_at: 1,
          updated_at: 1,
        },
        probe_state: "ok",
        probe_attempts: 0,
        audio_tracks: [],
        subtitle_tracks: [],
      }),
    );

    renderItemDetailPage();

    expect(await screen.findByRole("heading", { name: strings.detail.overview })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.detail.cast })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.detail.crew })).toBeInTheDocument();
    expect(screen.getByText(strings.detail.year)).toBeInTheDocument();
    expect(screen.getByText(strings.detail.runtimeLabel)).toBeInTheDocument();
    // Runtime comes from the probe (5400s = 90m), not the metadata value.
    expect(screen.getByText("90m")).toBeInTheDocument();
  });

  it("handles missing overview, cast, and crew gracefully", async () => {
    const item = makeItem({
      id: "item-1",
      title: "Minimal Item",
      overview: null,
      cast: [],
      crew: [],
      genres: [],
    });
    itemGetMock.mockResolvedValue(apiOk(item));

    renderItemDetailPage();

    expect(await screen.findByRole("heading", { name: "Minimal Item" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: strings.detail.overview })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: strings.detail.cast })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: strings.detail.crew })).not.toBeInTheDocument();
  });

  it("FavoriteButton shows a filled heart when favorited", async () => {
    const item = makeItem({ id: "item-1", favorited: true });
    itemGetMock.mockResolvedValue(apiOk(item));

    renderItemDetailPage();

    const button = await screen.findByRole("button", { name: strings.detail.unfavorite });
    expect(button).toHaveAttribute("aria-pressed", "true");
    const heart = button.querySelector("svg");
    expect(heart?.classList.contains("fill-current")).toBe(true);
  });

  it("FavoriteButton shows an outlined heart when not favorited", async () => {
    const item = makeItem({ id: "item-1", favorited: false });
    itemGetMock.mockResolvedValue(apiOk(item));

    renderItemDetailPage();

    const button = await screen.findByRole("button", { name: strings.detail.favorite });
    expect(button).toHaveAttribute("aria-pressed", "false");
  });

  it("toggles against the optimistic value while the detail refetch is in flight", async () => {
    const item = makeItem({ id: "item-1", title: "Test Movie", favorited: false });
    // First fetch: not favorited. The post-mutation refetch stays in flight
    // so the second click lands in the settle→refetch window.
    itemGetMock.mockResolvedValueOnce(apiOk(item)).mockReturnValue(new Promise(() => {}));
    favoritePutMock.mockResolvedValue(apiOk(undefined));
    favoriteDeleteMock.mockResolvedValue(apiOk(undefined));

    renderItemDetailPage();

    const favoriteButton = await screen.findByRole("button", { name: strings.detail.favorite });
    fireEvent.click(favoriteButton); // favorite → PUT

    await vi.waitFor(() => expect(favoritePutMock).toHaveBeenCalledWith("item-1"));
    await vi.waitFor(() => expect(favoriteButton).toBeEnabled());

    // The button now reads the optimistic cache (favorited=true), so this
    // click must unfavorite via DELETE — not re-send the stale PUT direction.
    fireEvent.click(favoriteButton);
    await vi.waitFor(() => expect(favoriteDeleteMock).toHaveBeenCalledWith("item-1"));
  });

  it("shows an error note and reverts the heart when the favorite mutation fails", async () => {
    const item = makeItem({ id: "item-1", title: "Test Movie", favorited: false });
    itemGetMock.mockResolvedValue(apiOk(item));
    favoritePutMock.mockRejectedValue(new Error("Network error"));

    renderItemDetailPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.detail.favorite }));

    expect(await screen.findByRole("alert")).toHaveTextContent(strings.detail.favoriteFailed);
    expect(screen.getByRole("button", { name: strings.detail.favorite })).toHaveAttribute("aria-pressed", "false");
  });

  it("links cast members to their person page by person_id", async () => {
    const item = makeItem({
      id: "item-1",
      title: "Cast Link",
      cast: [
        { id: "credit-1", person_id: "person-42", name: "Actor One", character_name: "Hero", billing_order: 1, headshot_url: null },
      ],
    });
    itemGetMock.mockResolvedValue(apiOk(item));

    const { router } = renderItemDetailPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.detail.openPerson("Actor One") }));

    // The credit row id must not leak into the URL — the people endpoint wants the person id.
    await vi.waitFor(() => {
      expect(router.state.location.pathname).toBe("/person/person-42");
    });
  });

  it("collapses long casts behind a Show more toggle", async () => {
    const cast = Array.from({ length: 10 }, (_, i) => ({
      id: `c-${i + 1}`,
      person_id: `p-${i + 1}`,
      name: `Actor ${i + 1}`,
      character_name: null,
      billing_order: i + 1,
      headshot_url: null,
    }));
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Big Cast", cast })));

    renderItemDetailPage();

    expect(await screen.findByText("Actor 1")).toBeInTheDocument();
    expect(screen.queryByText("Actor 9")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.detail.showMore }));

    expect(screen.getByText("Actor 9")).toBeInTheDocument();
    expect(screen.getByText("Actor 10")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.detail.showLess })).toBeInTheDocument();
  });

  it("renders genre chips title-cased and links to the genre page", async () => {
    const item = makeItem({ id: "item-1", title: "Genred", genres: [{ id: "g-1", key: "science_fiction", name: "science fiction" }] });
    itemGetMock.mockResolvedValue(apiOk(item));

    renderItemDetailPage();

    expect(await screen.findByText("Science Fiction")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.detail.openGenre("Science Fiction") })).toBeInTheDocument();
  });

  it("renders a technical details block when probe data exists", async () => {
    itemGetMock.mockResolvedValue(
      apiOk(makeItem({ id: "item-1", title: "Probed", runtime: 90, provider: "tmdb" })),
    );
    technicalInfoMock.mockResolvedValue(
      apiOk({
        summary: {
          container: "matroska,webm",
          video_codec: "h264",
          audio_codec: "aac",
          resolution_width: 1920,
          resolution_height: 1080,
          duration_seconds: 7500,
          created_at: 1,
          updated_at: 1,
        },
        probe_state: "ok",
        probe_attempts: 0,
        audio_tracks: [],
        subtitle_tracks: [],
      }),
    );

    renderItemDetailPage();

    // Probe-derived runtime wins over the metadata value (7500s = 125m, not 90m).
    expect((await screen.findAllByText("125m")).length).toBeGreaterThan(0);
    expect(screen.queryByText("90m")).not.toBeInTheDocument();
    expect(screen.getByText("1920×1080")).toBeInTheDocument();
    expect(screen.getByText("MKV")).toBeInTheDocument();
    expect(screen.getByText("H.264")).toBeInTheDocument();
    expect(screen.getByText("AAC")).toBeInTheDocument();
    expect(screen.getByText(strings.detail.metadataProvider)).toBeInTheDocument();
    expect(screen.getByText("TMDb")).toBeInTheDocument();
  });

  it("extracts the year from release_date when the metadata year is missing", async () => {
    const item = makeItem({ id: "item-1", title: "Dated", year: null, release_date: "2015-06-01" });
    itemGetMock.mockResolvedValue(apiOk(item));

    renderItemDetailPage();

    expect((await screen.findAllByText("2015")).length).toBeGreaterThan(0);
  });

  it("hides probe rows for an unprobed item", async () => {
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Unprobed" })));

    renderItemDetailPage();

    expect(await screen.findByRole("heading", { name: "Unprobed" })).toBeInTheDocument();
    expect(screen.queryByText("1920×1080")).not.toBeInTheDocument();
  });

  it("renders the ranked More like this row, excluding the item itself and other kinds", async () => {
    const item = makeItem({ id: "item-1", title: "Starred", genres: [{ id: "g-1", key: "action", name: "action" }] });
    itemGetMock.mockResolvedValue(apiOk(item));
    relatedMock.mockResolvedValue(
      apiOk({
        items: [
          makeMovieEntry({ id: "item-2", title: "Related Film" }),
          makeTvEntry({ show: { id: "show-ep", title: "An Episode", library_id: "lib-tv", needs_review: false, created_at: 1, updated_at: 1 } }),
          makeMusicEntry({ id: "tr-1", title: "A Track" }),
          makeMovieEntry({ id: "item-1", title: "Starred" }),
        ],
        total: 4,
        offset: 0,
        limit: 12,
      }),
    );

    renderItemDetailPage();

    expect(await screen.findByRole("heading", { name: strings.detail.related })).toBeInTheDocument();
    expect(relatedMock).toHaveBeenCalledWith("item-1");
    // The title renders both in the hover overlay and under the art.
    expect(screen.getAllByText("Related Film").length).toBeGreaterThan(0);
    // Never episodes or music in a movie's row, never the item itself.
    expect(screen.queryByText("An Episode")).not.toBeInTheDocument();
    expect(screen.queryByText("A Track")).not.toBeInTheDocument();
  });

  it("recommends shows for an episode instead of episodes", async () => {
    const showsListMock = resolve("shows.related.get");
    const seasonGetMock = resolve("shows.seasons.getById.get");
    const item = makeItem({ id: "ep-1", title: "Pilot", season_id: "season-1", library_id: "lib-tv" });
    itemGetMock.mockResolvedValue(apiOk(item));
    // The episode's own show is resolved through its season so it can be excluded.
    seasonGetMock.mockResolvedValue(
      apiOk({ season: { id: "season-1", show_id: "show-1", season_number: 1, created_at: 1, updated_at: 1 }, show: { id: "show-1", title: "This Show" } }),
    );
    showsListMock.mockResolvedValue(
      apiOk([
        { id: "show-2", library_id: "lib-tv", title: "Other Show", created_at: 1, updated_at: 1 },
        { id: "show-1", library_id: "lib-tv", title: "This Show", created_at: 1, updated_at: 1 },
      ]),
    );

    const { router } = renderItemDetailPage();

    expect(await screen.findByRole("heading", { name: strings.detail.related })).toBeInTheDocument();
    expect(screen.getAllByText("Other Show").length).toBeGreaterThan(0);
    expect(screen.getByRole("heading", { name: "This Show" })).toBeInTheDocument();
    // The current show is still excluded from the related row (no detail link).
    expect(
      screen.queryByRole("button", { name: strings.itemActions.openDetails("This Show") }),
    ).not.toBeInTheDocument();
    expect(showsListMock).toHaveBeenCalledWith("show-1");

    fireEvent.click(screen.getByRole("button", { name: strings.itemActions.openDetails("Other Show") }));
    await vi.waitFor(() => {
      expect(router.state.location.pathname).toBe("/show/show-2");
    });
  });

  it("links an episode back to its season", async () => {
    const seasonGetMock = resolve("shows.seasons.getById.get");
    const item = makeItem({ id: "ep-1", title: "Pilot", season_id: "season-1" });
    itemGetMock.mockResolvedValue(apiOk(item));
    seasonGetMock.mockResolvedValue(
      apiOk({ season: { id: "season-1", show_id: "show-1", season_number: 2, created_at: 1, updated_at: 1 }, show: { id: "show-1", title: "Example Title" } }),
    );

    const { router } = renderItemDetailPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.detail.backToSeason(2) }));
    await vi.waitFor(() => {
      expect(router.state.location.pathname).toBe("/season/season-1");
    });
  });

  it("renders crew under cast with their jobs as roles, linking to the person page", async () => {
    const item = makeItem({
      id: "item-1",
      title: "Crewed",
      cast: [
        { id: "c-1", person_id: "p-1", name: "RZA", character_name: "Bobby Digital", billing_order: 1, headshot_url: null },
      ],
      crew: [
        { id: "cr-1", person_id: "p-2", name: "Quentin Tarantino", job: "Director", headshot_url: null },
      ],
    });
    itemGetMock.mockResolvedValue(apiOk(item));

    const { router } = renderItemDetailPage();

    // Provider names are already cased; title-casing would mangle "RZA" → "Rza".
    expect(await screen.findByText("RZA")).toBeInTheDocument();
    expect(screen.getByText("Bobby Digital")).toBeInTheDocument();
    expect(screen.getByText("Quentin Tarantino")).toBeInTheDocument();
    expect(screen.getByText("Director")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.detail.openPerson("Quentin Tarantino") }));
    await vi.waitFor(() => {
      expect(router.state.location.pathname).toBe("/person/p-2");
    });
  });

  it("does not show a Show more toggle when the cast fits the collapsed limit", async () => {
    const cast = Array.from({ length: 8 }, (_, i) => ({
      id: `c-${i + 1}`,
      person_id: `p-${i + 1}`,
      name: `Actor ${i + 1}`,
      character_name: null,
      billing_order: i + 1,
      headshot_url: null,
    }));
    itemGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-1", title: "Fit Cast", cast })));

    renderItemDetailPage();

    expect(await screen.findByText("Actor 8")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.detail.showMore })).not.toBeInTheDocument();
  });
});
