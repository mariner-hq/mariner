import { useMemo } from "react";
import { useNavigate } from "@tanstack/react-router";
import { CinemaHero, type CinemaHeroSlide } from "@/components/media/CinemaHero";
import { MediaRow } from "@/components/media/MediaRow";
import { SimpleHero } from "@/components/media/SimpleHero";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { WelcomeTour } from "@/features/onboarding/WelcomeTour";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Button } from "@/components/ui/Button";
import { useHomeFeed } from "@/hooks/use-items";
import { useCurrentUser } from "@/hooks/use-auth";
import { isTvEntry, type LibraryItemResponse } from "@/lib/library-item";
import { episodeContextLabel, itemDisplayTitle } from "@/lib/item-title";
import { POSTER_ASPECTS } from "@/lib/constants";
import { setPlaybackLaunch } from "@/features/player/lib/playback-launch";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];

/** Hero carousel depth — the server already caps featured, this guards. */
const HERO_SLIDES = 6;

const FAVORITES_ROW_LIMIT = 12;

/** Hero meta line: year · rating, plus runtime for movies/music (TV shows carry none). */
function heroMeta(entry: LibraryItemResponse): string {
  if (isTvEntry(entry)) {
    const show = entry.show;
    return strings.detail.yearAndRating(show.year, show.content_rating);
  }
  const item = entry.item;
  return [
    strings.detail.yearAndRating(item.year, item.content_rating),
    item.runtime ? strings.detail.runtime(item.runtime) : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

/** Map featured entries to hero slides: whole shows surface as the show and are
 *  not playable, movie/music entries unwrap to the playable item. */
function buildHeroSlides(entries: LibraryItemResponse[]): CinemaHeroSlide[] {
  return entries.slice(0, HERO_SLIDES).map((entry) => {
    if (isTvEntry(entry)) {
      const show = entry.show;
      return {
        id: show.id,
        title: show.title,
        meta: heroMeta(entry),
        overview: show.overview ?? null,
        artUrl: show.backdrop_url ?? show.poster_url,
        playable: false,
      };
    }
    const item = entry.item;
    return {
      id: item.id,
      title: itemDisplayTitle(item),
      eyebrow: item.genres[0]?.name,
      meta: heroMeta(entry),
      overview: item.overview ?? null,
      artUrl: item.backdrop_url ?? item.poster_url,
      playable: true,
      favorited: item.favorited,
    };
  });
}

/** Watched-fraction map for continue-watching, from the feed rows' saved
 *  positions — no extra request. */
function progressFrom(rows: ItemResponse[]): Record<string, number> {
  const map: Record<string, number> = {};
  for (const item of rows) {
    const pos = item.position_seconds;
    const dur = item.duration_seconds;
    if (typeof pos === "number" && typeof dur === "number" && dur > 0) {
      map[item.id] = Math.min(pos / dur, 1);
    }
  }
  return map;
}

/** Context-label map for up-next from the feed payload — no extra request. */
function contextsFrom(rows: ItemResponse[]): Record<string, string> {
  const map: Record<string, string> = {};
  for (const item of rows) {
    const label = episodeContextLabel(item);
    if (label) map[item.id] = label;
  }
  return map;
}

export function HomePage() {
  const { data: user } = useCurrentUser();
  // The whole home page is one request; the `?? []` guards stop a section from
  // crashing on undefined data.
  const feed = useHomeFeed();
  const navigate = useNavigate();
  const theme = useTheme();
  const heroMode = theme?.layout.hero ?? "cinema";

  // Deriving these lists behind memos keeps the section memos below stable: an
  // inline `feed.data?.featured ?? []` would be a fresh array every render.
  const feedData = feed.data;
  const featured = useMemo(() => feedData?.featured ?? [], [feedData]);
  const continueWatching = useMemo(() => feedData?.continue_watching ?? [], [feedData]);
  const upNext = useMemo(() => feedData?.up_next ?? [], [feedData]);
  const favorites = useMemo(() => feedData?.favorites.slice(0, FAVORITES_ROW_LIMIT) ?? [], [feedData]);
  const libraryRows = useMemo(() => feedData?.recently_added ?? [], [feedData]);
  const libraries = useMemo(() => feedData?.libraries ?? [], [feedData]);
  const totalItems = libraries.reduce((n, library) => n + library.item_count, 0);

  const heroSlides = useMemo(() => buildHeroSlides(featured), [featured]);
  // The ambient backdrop echoes the hero art until a card hover takes over.
  const defaultWash = heroSlides.find((slide) => slide.artUrl)?.artUrl ?? null;
  usePosterDefault(defaultWash);
  const progress = useMemo(() => progressFrom(continueWatching), [continueWatching]);
  const upNextContext = useMemo(() => contextsFrom(upNext), [upNext]);

  function goToItem(id: string) {
    void navigate({ to: "/item/$id", params: { id } });
  }

  function goToEntry(id: string, isShow: boolean) {
    void navigate({ to: isShow ? "/show/$id" : "/item/$id", params: { id } });
  }

  function goToPlayer(id: string) {
    // The continue-watching row already carries the saved position, so hand it to
    // the player: the resume dialog opens at the right spot without a second
    // round-trip that could disagree with the list.
    const row = continueWatching.find((item) => item.id === id);
    if (row?.position_seconds != null && row.position_seconds > 0) {
      setPlaybackLaunch(id, row.position_seconds, row.duration_seconds ?? 0);
    }
    void navigate({ to: "/player/$id", params: { id } });
  }

  // Wait for the feed before showing the empty state, or the role-aware CTA
  // would flash on a server that already has content.
  if (feed.isLoading) {
    return (
      <div className="space-y-12 py-4">
        <div className="hero-stage animate-pulse rounded-2xl bg-surface-container-high" />
        <div className="space-y-4">
          <div className="h-4 w-56 animate-pulse rounded bg-surface-container-high" />
          <div className="flex gap-4 overflow-hidden">
            {Array.from({ length: 6 }).map((_, index) => (
              // eslint-disable-next-line react/no-array-index-key -- static skeleton positions
<div key={index} className="aspect-2/3 w-36 shrink-0 animate-pulse rounded-xl bg-surface-container-high" />
            ))}
          </div>
        </div>
      </div>
    );
  }

  if (feed.isError) {
    return (
      <ErrorState
        role="status"
        title={strings.error.generic}
        action={
          <Button variant="outline" size="sm" onClick={() => void feed.refetch()}>
            {strings.error.retry}
          </Button>
        }
      />
    );
  }

  const nothingToShow =
    featured.length === 0 &&
    continueWatching.length === 0 &&
    upNext.length === 0 &&
    favorites.length === 0 &&
    libraryRows.length === 0;

  const noLibraries = libraries.length === 0;
  const noItems = !noLibraries && totalItems === 0;
  const nothingPresentable = !noLibraries && totalItems > 0 && nothingToShow;

  if (noLibraries || noItems || nothingPresentable) {
    // Three empty cases: no libraries at all (an admin can create the first),
    // libraries with no items yet (scan them, or wait), or libraries holding
    // items that none clear the home art/title gate for.
    const isAdmin = user?.is_admin === true;
    return (
      <>
        <WelcomeTour />
        <EmptyState
          title={
            noLibraries
              ? strings.home.emptyTitle
              : nothingPresentable
                ? strings.home.emptyNoArtTitle
                : strings.home.emptyNoItemsTitle
          }
          body={
            noLibraries
              ? isAdmin
                ? strings.home.emptyBody
                : strings.home.emptyAskOwner
              : nothingPresentable
                ? isAdmin
                  ? strings.home.emptyNoArtManageBody
                  : strings.home.emptyNoArtViewerBody
                : strings.home.emptyNoItems
          }
          action={
            isAdmin && noLibraries ? (
              <Button variant="accent" onClick={() => void navigate({ to: "/admin/libraries" })}>
                {strings.home.emptyAction}
              </Button>
            ) : isAdmin && nothingPresentable ? (
              <div className="flex flex-wrap justify-center gap-2">
                <Button variant="accent" onClick={() => void navigate({ to: "/admin/health" })}>
                  {strings.home.emptyNoArtHealth}
                </Button>
                <Button
                  variant="outline"
                  onClick={() => void navigate({ to: "/admin/settings" })}
                >
                  {strings.home.emptyNoArtProviders}
                </Button>
              </div>
            ) : isAdmin && noItems ? (
              <Button variant="accent" onClick={() => void navigate({ to: "/admin/libraries" })}>
                {strings.home.emptyGoToLibraries}
              </Button>
            ) : undefined
          }
        />
      </>
    );
  }

  return (
    <div className="space-y-12 py-4">
      <WelcomeTour />

      {featured.length > 0 && heroMode !== "none" && heroSlides.length > 0 && (
        <section className="space-y-4">
          <h2 className="text-label-md uppercase tracking-widest text-on-surface-variant">{strings.home.featured}</h2>
          {heroMode === "cinema" ? (
            <CinemaHero
              slides={heroSlides}
              onOpen={(slide) => goToEntry(slide.id, !slide.playable)}
              onPlay={(slide) => goToPlayer(slide.id)}
            />
          ) : (
            <SimpleHero
              slide={heroSlides[0]}
              onOpen={(slide) => goToEntry(slide.id, !slide.playable)}
              onPlay={(slide) => goToPlayer(slide.id)}
            />
          )}
        </section>
      )}

      {continueWatching.length > 0 && (
        <MediaRow
          variant="wide"
          title={strings.home.continueWatching}
          items={continueWatching}
          progress={progress}
          onSelect={goToItem}
          onPlay={goToPlayer}
        />
      )}

      {/* Up next — the server owns the sequence walk and omits shows already in
          continue watching; empty renders no section. */}
      {upNext.length > 0 && (
        <MediaRow
          variant="wide"
          title={strings.home.upNext}
          items={upNext}
          context={upNextContext}
          onSelect={goToItem}
          onPlay={goToPlayer}
        />
      )}

      {favorites.length > 0 && (
        <MediaRow
          title={strings.home.myFavorites}
          items={favorites}
          // Favorites mixes movies and TV episodes — force the movie 2:3
          // portrait so the rail reads uniform (same choice as FavoritesPage).
          aspect={POSTER_ASPECTS.movie}
          onSelect={goToItem}
        />
      )}

      {/* One "recently added" row per library, each titled by its own library. */}
      {libraryRows.map((row) => (
        <MediaRow
          key={row.library.id}
          title={row.library.name}
          items={row.recently_added}
          onSelect={goToEntry}
        />
      ))}
    </div>
  );
}
