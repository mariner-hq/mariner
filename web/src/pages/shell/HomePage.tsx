import { useNavigate } from "@tanstack/react-router";
import { MediaRow } from "@/components/media/media-row";
import { PresenceStrip } from "@/components/shell/presence-strip";
import { WelcomeTour } from "@/components/shell/welcome-tour";
import { EmptyState } from "@/components/ui/empty-state";
import { Button } from "@/components/ui/button";
import { usePresence } from "@/hooks/use-activity";
import { useContinueWatching, useFavorites, useLatestAdditions, useProgressMap } from "@/hooks/use-items";
import { useCurrentUser } from "@/hooks/use-auth";
import { strings } from "@/lib/strings";
import { useState } from "react";

export function HomePage() {
  const { data: user } = useCurrentUser();
  const { data: continueWatching } = useContinueWatching();
  const { data: latestAdditions } = useLatestAdditions();
  const { data: presence } = usePresence();
  const { data: progress } = useProgressMap();
  const { data: favorites } = useFavorites();
  const navigate = useNavigate();
  const [showTour, setShowTour] = useState(true);
  const name = user?.display_name ?? user?.username ?? strings.shell.fallbackName;

  function goToItem(id: string) {
    void navigate({ to: "/item/$id", params: { id } });
  }

  if (latestAdditions.length === 0) {
    return (
      <EmptyState
        title={strings.home.emptyTitle}
        body={strings.home.emptyBody}
        action={<Button variant="accent">{strings.home.emptyAction}</Button>}
      />
    );
  }

  return (
    <div className="space-y-10 py-4">
      {showTour && <WelcomeTour onDismiss={() => setShowTour(false)} />}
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
