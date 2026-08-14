import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { MediaRow } from "@/components/media/media-row";
import { PresenceStrip } from "@/components/shell/presence-strip";
import { WelcomeTour } from "@/components/shell/welcome-tour";
import { EmptyState } from "@/components/ui/empty-state";
import { LoadingState } from "@/components/ui/loading-state";
import { Button } from "@/components/ui/button";
import { usePresence } from "@/hooks/use-activity";
import { useContinueWatching, useFavorites, useLatestAdditions, useProgressMap } from "@/hooks/use-items";
import { useCurrentUser } from "@/hooks/use-auth";
import { useLibraries } from "@/hooks/use-libraries";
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
  const { data: latestAdditions = [], isLoading: additionsLoading, isError: additionsError } = useLatestAdditions();
  const { data: presence = [] } = usePresence();
  const { data: progress = {} } = useProgressMap();
  const { data: favorites = [] } = useFavorites();
  const { data: libraries = [], isLoading: librariesLoading } = useLibraries();
  const navigate = useNavigate();
  const [showTour, setShowTour] = useState(() => !readTourDone());
  const name = user?.display_name ?? user?.username ?? strings.shell.fallbackName;

  function goToItem(id: string) {
    void navigate({ to: "/item/$id", params: { id } });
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
  const queriesFailed = additionsError;

  if (queriesLoading) {
    return <LoadingState label={strings.common.loading} />;
  }

  if (!queriesFailed && latestAdditions.length === 0) {
    // P3.2: role-aware empty state. Two distinct cases:
    //   (a) No libraries at all → admin can create the first.
    //   (b) Libraries exist but have no items yet → scan them (or wait).
    const isAdmin = user?.is_admin === true;
    const hasLibraries = libraries.length > 0;

    return (
      <EmptyState
        title={hasLibraries ? strings.home.emptyTitle : strings.home.emptyTitle}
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
      <div>
        <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.home.greeting(name)}</h1>
        <p className="mt-1 text-body-md text-on-surface-variant">{strings.brand.tagline}</p>
      </div>
      <PresenceStrip entries={presence} />
      <MediaRow
        title={strings.home.continueWatching}
        items={continueWatching}
        progress={progress}
        onSelect={goToItem}
      />
      <MediaRow title={strings.home.latestAdditions} items={latestAdditions} onSelect={goToItem} />
      {favorites.length > 0 && (
        <MediaRow title={strings.home.recommended} items={favorites} onSelect={goToItem} />
      )}
    </div>
  );
}
