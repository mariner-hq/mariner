import { useMemo, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { CinemaHero, type CinemaHeroSlide } from "@/components/media/CinemaHero";
import { MediaRow } from "@/components/media/MediaRow";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { WelcomeTour } from "@/components/shell/WelcomeTour";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Button } from "@/components/ui/Button";
import { useHomeFeed } from "@/hooks/use-items";
import { useCurrentUser } from "@/hooks/use-auth";
import { isTvEntry, type LibraryItemResponse } from "@/lib/library-item";
import { episodeContextLabel, itemDisplayTitle } from "@/lib/item-title";
import { POSTER_ASPECTS } from "@/lib/constants";
import { setPlaybackLaunch } from "@/features/player/lib/playback-launch";
import { asPersonaKind } from "@/features/personas/lib/persona";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

/** Persisted "tour already seen" flag — the tour is first-visit only. */
const TOUR_DONE_KEY = "mariner.tour.done";

/** Hero carousel depth — the server already caps featured, this guards. */
const HERO_SLIDES = 6;

/** Home favorites rail cap — the top of the user's list, not the full grid. */
const FAVORITES_ROW_LIMIT = 12;

type ItemResponse = components["schemas"]["ItemResponse"];

function readTourDone(): boolean {
  // Storage can be unavailable (private mode, disabled cookies, some test
  // environments) — treat that as "never seen" rather than crashing.
  try {
    return window.localStorage.getItem(TOUR_DONE_KEY) === "done";
  } catch {
    return false;
  }
}

/** Hero meta line — year · rating; runtime only for playable items (TV
 *  shows carry no runtime). */
function heroMeta(entry: LibraryItemResponse, hideRating: boolean): string {
  if (isTvEntry(entry)) {
    const show = entry.show;
    return strings.detail.yearAndRating(show.year, hideRating ? null : show.content_rating);
  }
  const item = entry.item;
  return [
    strings.detail.yearAndRating(item.year, hideRating ? null : item.content_rating),
    item.runtime ? strings.detail.runtime(item.runtime) : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

/** Map the featured entries onto cinema-hero slides. Whole TV shows surface as
 *  the show (not an episode) and are not directly playable; movie/music
 *  entries unwrap to the playable item. The server guarantees poster +
 *  backdrop art for every featured entry, so the backdrop is the art. */
function buildHeroSlides(entries: LibraryItemResponse[], hideRating: boolean): CinemaHeroSlide[] {
  return entries.slice(0, HERO_SLIDES).map((entry) => {
    if (isTvEntry(entry)) {
      const show = entry.show;
      return {
        id: show.id,
        title: show.title,
        meta: heroMeta(entry, hideRating),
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
      meta: heroMeta(entry, hideRating),
      overview: item.overview ?? null,
      artUrl: item.backdrop_url ?? item.poster_url,
      playable: true,
      // The hero's quick-favorite heart (item-level; shows aren't favoritable).
      favorited: item.favorited,
    };
  });
}

/** Watched-fraction map for the continue-watching row, derived from the feed
 *  rows' own saved positions (no cache indirection, no extra request). */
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

/** Context-label map for the up-next row, derived from the feed's own payload
 *  (no extra request); unlabelled items keep their usual meta line. */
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
  // The whole home page is one request: the server decides what is
  // presentable per section (see GET /api/v1/home). `?? []` guards are the
  // swap insurance (ADR-047) so no section crashes on undefined data.
  const feed = useHomeFeed();
  const navigate = useNavigate();
  const [showTour, setShowTour] = useState(() => !readTourDone());

  // Deriving these lists behind memos keeps the section memos below stable
  // (a bare `feed.data?.featured ?? []` inline would be a fresh array every
  // render and defeat useMemo).
  const feedData = feed.data;
  const featured = useMemo(() => feedData?.featured ?? [], [feedData]);
  const continueWatching = useMemo(() => feedData?.continue_watching ?? [], [feedData]);
  const upNext = useMemo(() => feedData?.up_next ?? [], [feedData]);
  const favorites = useMemo(() => feedData?.favorites.slice(0, FAVORITES_ROW_LIMIT) ?? [], [feedData]);
  const libraryRows = useMemo(() => feedData?.recently_added ?? [], [feedData]);
  const libraries = useMemo(() => feedData?.libraries ?? [], [feedData]);
  const totalItems = libraries.reduce((n, library) => n + library.item_count, 0);

  const heroSlides = useMemo(
    () => buildHeroSlides(featured, asPersonaKind(user?.profile.kind) === "kid"),
    [featured, user?.profile.kind],
  );
  // The ambient backdrop echoes the hero's art by default — card hovers take
  // over from there.
  const defaultWash = heroSlides.find((slide) => slide.artUrl)?.artUrl ?? null;
  usePosterDefault(defaultWash);
  const progress = useMemo(() => progressFrom(continueWatching), [continueWatching]);
  const upNextContext = useMemo(() => contextsFrom(upNext), [upNext]);

  function goToItem(id: string) {
    void navigate({ to: "/item/$id", params: { id } });
  }

  /** Route a browse entry by kind: whole shows → /show/$id, items → /item/$id. */
  function goToEntry(id: string, isShow: boolean) {
    void navigate({ to: isShow ? "/show/$id" : "/item/$id", params: { id } });
  }

  function goToPlayer(id: string) {
    // The continue-watching row already carries the saved position — hand it
    // to the player so the resume dialog opens with the RIGHT position instead
    // of depending on a second round-trip that can disagree with the list.
    const row = continueWatching.find((item) => item.id === id);
    if (row?.position_seconds != null && row.position_seconds > 0) {
      setPlaybackLaunch(id, row.position_seconds, row.duration_seconds ?? 0);
    }
    void navigate({ to: "/player/$id", params: { id } });
  }

  function dismissTour() {
    try {
      window.localStorage.setItem(TOUR_DONE_KEY, "done");
    } catch {
      // Storage unavailable — the tour simply shows again next visit.
    }
    setShowTour(false);
  }

  // The empty state must only appear once the feed resolved — while loading
  // (or on a failed fetch) the role-aware CTA would flash on a server that
  // already has content (or a flaky network).
  if (feed.isLoading) {
    return (
      <div className="space-y-12 py-4">
        {/* Hero slab skeleton, then one poster rail. */}
        <div className="h-80 animate-pulse rounded-2xl bg-surface-container-high md:h-96 lg:h-105" />
        <div className="space-y-4">
          <div className="h-4 w-56 animate-pulse rounded bg-surface-container-high" />
          <div className="flex gap-4 overflow-hidden">
            {Array.from({ length: 6 }).map((_, index) => (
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

  if (libraries.length === 0 || totalItems === 0 || nothingToShow) {
    // Role-aware empty state. Two distinct cases:
    //   (a) No libraries at all → admin can create the first.
    //   (b) Libraries exist but have no items yet → scan them (or wait).
    const isAdmin = user?.is_admin === true;
    const hasLibraries = libraries.length > 0;
    return (
      <EmptyState
        title={hasLibraries ? strings.home.emptyNoItemsTitle : strings.home.emptyTitle}
        body={
          hasLibraries
            ? strings.home.emptyNoItems
            : isAdmin
              ? strings.home.emptyBody
              : strings.home.emptyAskOwner
        }
        action={
          isAdmin && !hasLibraries ? (
            <Button variant="accent" onClick={() => void navigate({ to: "/setup" })}>
              {strings.home.emptyAction}
            </Button>
          ) : isAdmin && hasLibraries ? (
            <Button variant="accent" onClick={() => void navigate({ to: "/admin/libraries" })}>
              {strings.home.emptyGoToLibraries}
            </Button>
          ) : undefined
        }
      />
    );
  }

  return (
    <div className="space-y-12 py-4">
      {showTour && <WelcomeTour onDismiss={dismissTour} />}

      {featured.length > 0 && (
        <section className="space-y-4">
          <h2 className="text-label-md uppercase tracking-widest text-on-surface-variant">{strings.home.featured}</h2>
          <CinemaHero
            slides={heroSlides}
            onOpen={(slide) => goToEntry(slide.id, !slide.playable)}
            onPlay={(slide) => goToPlayer(slide.id)}
          />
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

      {/* Up next — the server owns the sequence walk and omits shows the row
          would duplicate from continue watching; empty renders no section. */}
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

      {/* One "recently added" row per library — each library titles its own
          row (the server returns every library, never a merged first-three). */}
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
