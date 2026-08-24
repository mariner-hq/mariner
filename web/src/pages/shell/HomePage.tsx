import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { FeaturedCard } from "@/components/media/FeaturedCard";
import { MediaRow } from "@/components/media/MediaRow";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { PresenceStrip } from "@/components/shell/PresenceStrip";
import { WelcomeTour } from "@/components/shell/WelcomeTour";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Button } from "@/components/ui/Button";
import { usePresence } from "@/hooks/use-activity";
import { useContinueWatching, useLatestAdditions, useProgressMap } from "@/hooks/use-items";
import { useCurrentUser } from "@/hooks/use-auth";
import { useLibraries } from "@/hooks/use-libraries";
import { entryId, entryPosterCard, isTvEntry, type LibraryItemResponse } from "@/lib/library-item";
import { setPlaybackLaunch } from "@/features/player/lib/playback-launch";
import { strings } from "@/lib/strings";

/** Persisted "tour already seen" flag — the tour is first-visit only. */
const TOUR_DONE_KEY = "mariner.tour.done";

function readTourDone(): boolean {
  // Storage can be unavailable (private mode, disabled cookies, some test
  // environments) — treat that as "never seen" rather than crashing.
  try {
    return window.localStorage.getItem(TOUR_DONE_KEY) === "done";
  } catch {
    return false;
  }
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
  const { data: presence = [] } = usePresence();
  const progress = useProgressMap();
  const {
    data: libraries = [],
    isLoading: librariesLoading,
    isError: librariesError,
    refetch: refetchLibraries,
  } = useLibraries();
  const navigate = useNavigate();
  const [showTour, setShowTour] = useState(() => !readTourDone());
  const name = user?.display_name ?? user?.username ?? strings.shell.fallbackName;

  // The recently-added feed is tagged entries (movie/music items and whole tv
  // shows). TV shows surface whole — episodes never appear individually in the
  // hero/latest rows — and navigate to the show; movie/music entries are the
  // playable item.
  const additions = latestAdditions;

  // The ambient backdrop echoes the newest content with art.
  usePosterDefault(latestAdditions.map(entryPosterCard).find((item) => item.poster_url)?.poster_url ?? null);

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

  // Hero-card meta line — year · rating; runtime only for playable items (TV
  // shows carry no runtime).
  function homeMeta(entry: LibraryItemResponse) {
    if (isTvEntry(entry)) {
      const s = entry.show;
      return [
        strings.detail.yearAndRating(s.year, s.content_rating),
        null,
      ]
        .filter(Boolean)
        .join(" · ");
    }
    const m = entry.item;
    return [
      strings.detail.yearAndRating(m.year, m.content_rating),
      m.runtime ? strings.detail.runtime(m.runtime) : null,
    ]
      .filter(Boolean)
      .join(" · ");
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
      <div className="space-y-10 py-4">
        <div>
          <div className="h-8 w-72 animate-pulse rounded bg-surface-container-high" />
          <div className="mt-2 h-5 w-44 animate-pulse rounded bg-surface-container-high" />
        </div>
        <div className="grid gap-6 lg:grid-cols-2">
          {Array.from({ length: 2 }).map((_, index) => (
            <div key={index} className="aspect-video animate-pulse rounded-xl bg-surface-container-high" />
          ))}
        </div>
        <div className="space-y-3">
          <div className="h-7 w-56 animate-pulse rounded bg-surface-container-high" />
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
    <div className="space-y-10 py-4">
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
      <div>
        <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.home.welcomeBack(name)}</h1>
        <p className="mt-1 text-body-md text-on-surface-variant">{strings.brand.tagline}</p>
      </div>
      <PresenceStrip entries={presence} />

      {/* Hero cards come from the newest content so the section always renders
          when the library is populated — favorites/continue-watching may be
          empty on a fresh server. Both movies/music and whole TV shows feature
          here; TV shows surface as the show (never an episode). */}
      {additions.length > 0 && (
        <section className="space-y-3">
          <h2 className="text-headline-md font-headline-md text-on-surface">{strings.home.featured}</h2>
          <div className="grid gap-6 lg:grid-cols-2">
            {additions.slice(0, 2).map((entry) => {
              const isShow = isTvEntry(entry);
              return (
                <FeaturedCard
                  key={entryId(entry)}
                  item={entryPosterCard(entry)}
                  eyebrow={isShow ? undefined : entry.item.genres[0]?.name}
                  meta={homeMeta(entry)}
                  onClick={() => goToEntry(entryId(entry), isShow)}
                  onPlay={isShow ? undefined : () => goToPlayer(entry.item.id)}
                />
              );
            })}
          </div>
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
    </div>
  );
}
