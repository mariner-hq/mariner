import { useMemo, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { CinemaHero, type CinemaHeroSlide } from "@/components/media/CinemaHero";
import { MediaRow } from "@/components/media/MediaRow";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { WelcomeTour } from "@/components/shell/WelcomeTour";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Button } from "@/components/ui/Button";
import { useContinueWatching, useFavorites, useLatestAdditions, useProgressMap } from "@/hooks/use-items";
import { useCurrentUser } from "@/hooks/use-auth";
import { useLibraries } from "@/hooks/use-libraries";
import { isTvEntry, type LibraryItemResponse } from "@/lib/library-item";
import { itemDisplayTitle } from "@/lib/item-title";
import { POSTER_ASPECTS } from "@/lib/constants";
import { setPlaybackLaunch } from "@/features/player/lib/playback-launch";
import { strings } from "@/lib/strings";

/** Persisted "tour already seen" flag — the tour is first-visit only. */
const TOUR_DONE_KEY = "mariner.tour.done";

/** Hero carousel depth — newest entries become the spotlight slides. */
const HERO_SLIDES = 6;

/** Home favorites rail cap — the top of the user's list, not the full grid. */
const FAVORITES_ROW_LIMIT = 12;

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

/** Map the newest entries onto cinema-hero slides. Whole TV shows surface as
 *  the show (not an episode) and are not directly playable; movie/music
 *  entries unwrap to the playable item. Landscape backdrop first, poster as
 *  the universal fallback (ADR-068). */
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
    };
  });
}

export function HomePage() {
  const { data: user } = useCurrentUser();
  // `?? []` guards: mock hooks always provide initialData today; these defaults
  // are the swap insurance (ADR-047) so no row crashes on undefined data.
  const { data: continueWatching = [] } = useContinueWatching();
  const {
    data: latestAdditions = [],
    isLoading: additionsLoading,
    isError: additionsError,
    refetch: refetchAdditions,
  } = useLatestAdditions();
  const progress = useProgressMap();
  // Shares the FavoritesPage cache — the home rail reads the same first page,
  // so navigating to /favorites after a home visit never re-fetches page 1.
  const favorites = useFavorites();
  const favoriteItems = favorites.items.slice(0, FAVORITES_ROW_LIMIT);
  const {
    data: libraries = [],
    isLoading: librariesLoading,
    isError: librariesError,
    refetch: refetchLibraries,
  } = useLibraries();
  const navigate = useNavigate();
  const [showTour, setShowTour] = useState(() => !readTourDone());

  // The recently-added feed is tagged entries (movie/music items and whole tv
  // shows). TV shows surface whole — episodes never appear individually in the
  // hero/latest rows — and navigate to the show; movie/music entries are the
  // playable item.
  const additions = latestAdditions;

  const heroSlides = useMemo(() => buildHeroSlides(additions), [additions]);
  // The ambient backdrop echoes the hero's art by default (the newest content
  // with art) — card hovers take over from there.
  const defaultWash = heroSlides.find((slide) => slide.artUrl)?.artUrl ?? null;
  usePosterDefault(defaultWash);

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

  // The empty state must only appear once queries resolved — while loading
  // (or on a failed fetch) `latestAdditions` is `[]` and an admin would
  // otherwise see the "Add your first library" CTA on a server that already
  // has content (or a flaky network), potentially starting a duplicate setup.
  const queriesLoading = additionsLoading || librariesLoading;
  const queriesFailed = additionsError || librariesError;
  const retryQueries = () => {
    void refetchAdditions();
    void refetchLibraries();
  };

  if (queriesLoading) {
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

  if (!queriesFailed && latestAdditions.length === 0) {
    // P3.2: role-aware empty state. Two distinct cases:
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
          ) : isAdmin ? (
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
      {queriesFailed && (
        <ErrorState
          role="status"
          title={strings.error.generic}
          action={
            <Button variant="outline" size="sm" onClick={retryQueries}>
              {strings.error.retry}
            </Button>
          }
        />
      )}

      {/* Cinema hero — the spotlight comes from the newest content so the
          section always renders when the library is populated (favorites and
          continue-watching may be empty on a fresh server). */}
      {additions.length > 0 && (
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
      <MediaRow title={strings.home.latestAdditions} items={additions} onSelect={goToEntry} />
      {favoriteItems.length > 0 && (
        <MediaRow
          title={strings.home.myFavorites}
          items={favoriteItems}
          // Favorites mixes movies and TV episodes — force the movie 2:3
          // portrait so the rail reads uniform (same choice as FavoritesPage).
          aspect={POSTER_ASPECTS.movie}
          onSelect={goToItem}
        />
      )}
    </div>
  );
}
