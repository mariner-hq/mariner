import { useNavigate } from "@tanstack/react-router";
import { MonitorSmartphone } from "lucide-react";
import { MediaRow } from "@/components/media/MediaRow";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { Skeleton } from "@/components/ui/Skeleton";
import { HomeEmptyState } from "@/features/home/components/HomeEmptyState";
import { ListenSpotlight } from "@/features/home/components/ListenSpotlight";
import { TogetherSpotlight } from "@/features/home/components/TogetherSpotlight";
import { WatchSpotlight } from "@/features/home/components/WatchSpotlight";
import { selectHomeRoom, selectHomeSpotlight, videoFeed, watchProgress } from "@/features/home/lib/home-spotlight";
import { surfaces } from "@/lib/surfaces";
import { useHomeDirectionalFocus } from "@/features/home/hooks/use-home-directional-focus";
import { WelcomeTour } from "@/features/onboarding/WelcomeTour";
import { useActiveParties } from "@/features/party/hooks/use-active-parties";
import { setPlaybackLaunch } from "@/features/player/lib/playback-launch";
import { useMusicPlayback } from "@/features/player/hooks/use-music-playback";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { useCurrentUser } from "@/hooks/use-auth";
import { useHomeFeed } from "@/hooks/use-items";
import { POSTER_ASPECTS } from "@/lib/constants";
import { episodeContextLabel, itemDisplayTitle } from "@/lib/item-title";
import { entryId, isTvEntry } from "@/lib/library-item";
import { strings } from "@/lib/strings";

export function HomePage() {
  const { data: user } = useCurrentUser();
  const feed = useHomeFeed();
  const navigate = useNavigate();
  const theme = useTheme();
  const musicPlayback = useMusicPlayback();
  const hero = theme?.layout.hero ?? "cinema";
  const showSpotlight = hero !== "none";
  const simple = hero === "simple" || theme?.layout.chrome === "flat";
  const fullNavigation = (theme?.layout.navSet ?? (user?.profile.kind === "kid" ? "kid" : "full")) === "full";
  // The shell's room indicator owns polling. Home only observes the shared cache.
  const parties = useActiveParties({ enabled: showSpotlight && fullNavigation, refetchInterval: false });
  const room = showSpotlight && fullNavigation && !parties.isError ? selectHomeRoom(parties.data) : undefined;
  const data = feed.data && !surfaces.music ? videoFeed(feed.data) : feed.data;
  const homeRegion = useHomeDirectionalFocus(Boolean(data));
  const selection = data && showSpotlight ? selectHomeSpotlight(data) : undefined;
  const featured = selection?.featured;
  const watchItem = selection?.resume ?? selection?.next;
  const watch = watchItem ?? (featured && (isTvEntry(featured) ? featured.show : featured.item));
  const watchId = watch?.id;
  const isShow = featured !== undefined && isTvEntry(featured);
  const musicLibrary = selection?.musicLibrary;
  const activeTrack = musicPlayback?.activeTrack;
  const currentTrack = data?.libraries.some((library) => library.type === "music" && library.id === activeTrack?.library_id)
    ? activeTrack : undefined;
  const track = currentTrack ?? selection?.musicResume ?? selection?.newestTrack ?? selection?.favoriteTrack;
  const resumeTrack = Boolean(currentTrack || selection?.musicResume);
  const playingTrack = track !== undefined && musicPlayback?.activeId === track.id && musicPlayback.playing;
  const canStartRoom = fullNavigation && parties.isSuccess && !room && watchId !== undefined && !isShow;
  usePosterDefault(simple || theme?.layout.motion === "reduced" ? null : watch?.backdrop_url ?? null);

  function goToItem(id: string) {
    void navigate({ to: "/item/$id", params: { id } });
  }

  function goToEntry(id: string, show: boolean) {
    void navigate({ to: show ? "/show/$id" : "/item/$id", params: { id } });
  }

  function goToPlayer(id: string) {
    const item = data?.continue_watching.find((row) => row.id === id);
    if (item?.position_seconds != null && item.position_seconds > 0) {
      setPlaybackLaunch(id, item.position_seconds, item.duration_seconds ?? 0);
    }
    void navigate({ to: "/player/$id", params: { id } });
  }

  if (feed.isLoading) {
    return (
      <div className="home-shell space-y-6 py-6" aria-busy="true">
        <Skeleton className="h-10 w-48 rounded-lg" />
        {showSpotlight && (
          <div className="home-spotlight home-spotlight-loading">
            <Skeleton className="home-watch rounded-xl" />
            <Skeleton className="home-listen rounded-xl" />
            <Skeleton className="home-together rounded-xl" />
          </div>
        )}
        <Skeleton className="h-6 w-40 rounded-lg" />
        <div className="grid grid-cols-2 gap-4 md:grid-cols-4">
          {[0, 1, 2, 3].map((slot) => <Skeleton key={slot} className="aspect-video rounded-lg" />)}
        </div>
      </div>
    );
  }

  if (!data) {
    return (
      <ErrorState
        role="status"
        title={strings.error.generic}
        action={<Button variant="outline" size="sm" onClick={() => void feed.refetch()}>{strings.error.retry}</Button>}
      />
    );
  }

  const musicLibraries = new Set(data.libraries.filter((library) => library.type === "music").map(({ id }) => id));
  const continueWatching = data.continue_watching.filter((item) =>
    item.id !== selection?.resume?.id && !musicLibraries.has(item.library_id));
  const continueListening = data.continue_watching.filter((item) =>
    item.id !== track?.id && musicLibraries.has(item.library_id));
  const upNext = data.up_next.filter((item) => item.id !== selection?.next?.id);
  const discovery = featured
    ? data.featured.filter((entry) => entry.kind !== featured.kind || entryId(entry) !== watchId)
    : data.featured;
  const favorites = data.favorites.slice(0, 12);
  const hasLibraries = data.libraries.length > 0;
  const hasItems = data.libraries.some((library) => library.item_count > 0);
  const hasRows = continueWatching.length > 0 || continueListening.length > 0 || upNext.length > 0 || discovery.length > 0
    || favorites.length > 0 || data.recently_added.length > 0;
  const hasSpotlight = Boolean(watch || (hasItems && musicLibrary) || room);
  const hasPresentableMedia = Boolean(watch || track || hasRows);
  const name = user?.profile.display_name || user?.display_name || user?.username;

  return (
    <div ref={homeRegion} className="home-shell space-y-6 pt-2 pb-6 md:space-y-8 md:pt-6">
      <WelcomeTour />
      <div className="home-welcome flex items-center justify-between gap-3">
        <h1 className="min-w-0 wrap-break-word text-headline-md font-headline-md text-on-surface md:text-headline-lg md:font-headline-lg">
          {name ? strings.home.welcomeByName(name) : strings.home.welcome}
        </h1>
        {surfaces.remote && fullNavigation && hasItems && (
          <Button type="button" variant="ghost" className="min-h-11 min-w-11 shrink-0 px-2" aria-label={strings.home.remote} onClick={() => void navigate({ to: "/remote" })}>
            <MonitorSmartphone className="size-4" aria-hidden="true" />
            <span className="hidden sm:inline">{strings.home.remote}</span>
          </Button>
        )}
      </div>

      {hasSpotlight && (
        <section
          aria-label={strings.home.spotlight}
          className="home-spotlight"
          data-simple={simple || undefined}
        >
          {watch && watchId && (
            <WatchSpotlight
              media={watch}
              context={watchItem && episodeContextLabel(watchItem)}
              simple={simple}
              label={selection?.resume ? strings.home.continueWatching : selection?.next ? strings.home.upNext : strings.home.featured}
              resumeItem={selection?.resume}
              onDetails={() => goToEntry(watchId, isShow)}
              onPlay={isShow ? undefined : () => goToPlayer(watchId)}
            />
          )}
          {hasItems && musicLibrary && (
            <ListenSpotlight
              item={track}
              libraryName={data.libraries.find((library) => library.id === track?.library_id)?.name ?? musicLibrary.name}
              label={playingTrack ? strings.music.nowPlaying : resumeTrack ? strings.home.continueListening : selection.newestTrack ? strings.home.newMusic : track ? strings.home.favoriteMusic : strings.home.browseMusic}
              resume={resumeTrack}
              playing={playingTrack}
              onBrowse={() => void navigate({ to: "/music" })}
              onDetails={track && (() => {
                if (track.album_id) void navigate({ to: "/album/$id", params: { id: track.album_id } });
                else goToItem(track.id);
              })}
              onPlay={track && (() => {
                if (!musicPlayback) goToPlayer(track.id);
                else if (musicPlayback.activeId === track.id) musicPlayback.toggle();
                else musicPlayback.play([track.id], 0, Boolean(selection.musicResume));
              })}
            />
          )}
          {room ? (
            <TogetherSpotlight
              room={room}
              simple={simple}
              onOpen={() => void navigate({ to: "/party/$id", params: { id: room.id } })}
            />
          ) : canStartRoom && watch && (
            <TogetherSpotlight itemId={watchId} title={itemDisplayTitle(watch) ?? strings.home.untitled} poster={watch.poster_url} simple={simple} />
          )}
        </section>
      )}

      {!hasPresentableMedia && (
        <HomeEmptyState
          hasLibraries={hasLibraries}
          hasItems={hasItems}
          isAdmin={user?.is_admin === true}
          onNavigate={(to) => void navigate({ to })}
        />
      )}

      {continueWatching.length > 0 && (
        <MediaRow
          scrollId="home-resume"
          variant="wide"
          title={strings.home.continueWatching}
          items={continueWatching}
          progress={Object.fromEntries(continueWatching.map((item) => [item.id, watchProgress(item)?.fraction ?? 0]))}
          onSelect={goToItem}
          onPlay={goToPlayer}
        />
      )}
      {upNext.length > 0 && (
        <MediaRow
          scrollId="home-next"
          variant="wide"
          title={strings.home.upNext}
          items={upNext}
          context={Object.fromEntries(upNext.map((item) => [item.id, episodeContextLabel(item) ?? ""]))}
          onSelect={goToItem}
          onPlay={goToPlayer}
        />
      )}
      {continueListening.length > 0 && (
        <MediaRow
          scrollId="home-listening"
          title={strings.home.continueListening}
          items={continueListening}
          aspect={POSTER_ASPECTS.music}
          onSelect={goToItem}
          onPlay={(id) => {
            if (musicPlayback) musicPlayback.play([id], 0, true);
            else goToPlayer(id);
          }}
        />
      )}
      {discovery.length > 0 && (
        <MediaRow
          scrollId="home-featured"
          title={featured ? strings.home.moreToDiscover : strings.home.featured}
          items={discovery}
          onSelect={goToEntry}
        />
      )}
      {favorites.length > 0 && (
        <MediaRow scrollId="home-favorites" title={strings.home.myFavorites} items={favorites} aspect={POSTER_ASPECTS.movie} onSelect={goToItem} />
      )}
      {data.recently_added.map(({ library, recently_added }) => (
        <MediaRow key={library.id} scrollId={`home-library-${library.id}`} title={library.name} items={recently_added} aspect={library.type === "music" ? POSTER_ASPECTS.music : undefined} onSelect={goToEntry} />
      ))}
    </div>
  );
}
