import { useEffect, useState } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { ArrowLeft, Captions, Download, Image, Pencil, Play } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { AddToCollectionButton } from "@/components/collections/AddToCollectionButton";
import { DownloadDialog } from "@/components/downloads/DownloadDialog";
import { usePosterPin } from "@/components/media/PosterHoverProvider";
import { useCurrentUser } from "@/hooks/use-auth";
import { useEpisodeArt } from "@/hooks/use-episode-poster";
import { useItem, useProgressMap, useRelatedItems, useRelatedShows, useResumeRow, useSeason, useTechnicalInfo } from "@/hooks/use-items";
import { useLibrary } from "@/hooks/use-libraries";
import { entryPosterCard } from "@/lib/library-item";
import { itemDisplayTitle } from "@/lib/item-title";
import type { PosterCardData } from "@/components/media/PosterCard";
import { ArtPickerDialog } from "./components/ArtPickerDialog";
import { MetadataEditDialog } from "./components/MetadataEditDialog";
import { DetailHero } from "./components/DetailHero";
import { DetailHeroSkeleton } from "./components/DetailHeroSkeleton";
import { GenreChips } from "./components/GenreChips";
import { ItemDetailSidebar } from "./components/ItemDetailSidebar";
import { PlaybackModeBadge } from "./components/PlaybackModeBadge";
import { TrailersSection } from "./components/TrailersSection";
import { WatchTogetherButton } from "@/features/party/components/WatchTogetherButton";
import { SubtitlePickerDialog } from "@/features/subtitles/components/SubtitlePickerDialog";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { CAST_COLLAPSED, CREW_COLLAPSED, CreditRow, ExpandToggle, FavoriteButton } from "./components/ItemDetailShared";
import { RelatedItems } from "./components/RelatedItems";
import { extractYear } from "@/lib/format";
import { setPlaybackLaunch } from "@/features/player/lib/playback-launch";
import { strings } from "@/lib/strings";

export function ItemDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/item/$id" });
  const navigate = useNavigate();
  const { data: item, isLoading } = useItem(id);
  // The library type is the authoritative "can this item have subtitles?" —
  // albums/track numbers are unreliable (a loose song has no album). Only
  // movie/TV libraries carry video with subtitle tracks.
  const { data: library } = useLibrary(item?.library_id ?? "");
  const canHaveSubtitles = library?.type === "movie" || library?.type === "tv";
  const { data: currentUser } = useCurrentUser();
  const theme = useTheme();
  const showRating = theme?.capabilities.showRatingText ?? true;
  // Art curation and per-field metadata overrides are admin-only (the server
  // refuses both for non-admins).
  const isAdmin = currentUser?.is_admin === true;
  const progressMap = useProgressMap();
  const { data: technical } = useTechnicalInfo(id);
  const { related: relatedItems } = useRelatedItems(item);
  // Episodes recommend shows; the containing show is excluded by resolving it
  // through the season (the item itself only knows its season_id).
  const { data: seasonData } = useSeason(item?.season_id ?? "");
  const { related: relatedShows } = useRelatedShows(
    item?.season_id ? item.library_id : "",
    seasonData?.show.id ?? "",
  );
  const [castExpanded, setCastExpanded] = useState(false);
  const [crewExpanded, setCrewExpanded] = useState(false);
  const [artOpen, setArtOpen] = useState(false);
  const [editOpen, setEditOpen] = useState(false);
  const [subtitlesOpen, setSubtitlesOpen] = useState(false);
  const [downloadOpen, setDownloadOpen] = useState(false);
  const pinPoster = usePosterPin();
  // The continue-watching row (if any) — powers the Resume button's launch
  // hint. Called unconditionally (hooks must not follow early returns).
  const resume = useResumeRow(item?.id ?? "");

  // The item's own art is always the ambient backdrop here — card hovers in
  // the related row must not repaint it. Episodes without art fall back to
  // the season, then the show (UI-only — the season page uses the same chain).
  const { poster: heroPoster, backdrop: heroBackdrop } = useEpisodeArt(item ?? {});
  useEffect(() => {
    pinPoster(heroPoster);
  }, [pinPoster, heroPoster]);

  if (isLoading) {
    return <DetailHeroSkeleton chips actions={4} body />;
  }

  if (!item) {
    return (
      <EmptyState title={strings.detail.notFound} body={strings.detail.notFoundBody} />
    );
  }

  // The file is the source of truth for runtime: probe duration when the item
  // has been probed, falling back to nothing (not the metadata value).
  const runtimeMinutes =
    technical?.summary?.duration_seconds != null ? Math.round(technical.summary.duration_seconds / 60) : null;
  const effectiveYear = item.year ?? extractYear(item.release_date);
  const progress = progressMap[item.id];
  const visibleCast = castExpanded ? item.cast : item.cast.slice(0, CAST_COLLAPSED);
  const visibleCrew = crewExpanded ? item.crew : item.crew.slice(0, CREW_COLLAPSED);
  const isEpisode = item.season_id != null;
  const related: PosterCardData[] = isEpisode
    ? relatedShows
    : relatedItems.map(entryPosterCard);
  const seasonId = item.season_id;
  // Episodes lead with the show anchor (`Brooklyn Nine-Nine (S2E5): …`),
  // matching the player — never a bare episode title. Movies keep their title.
  const episodeLabel =
    seasonData && item.episode_number != null
      ? strings.detail.episodeNumber(seasonData.season.season_number, item.episode_number)
      : "";
  const itemTitle = itemDisplayTitle(item);
  const heroTitle =
    isEpisode && seasonData
      ? episodeLabel
        ? strings.player.episodeTitle(seasonData.show.title, episodeLabel, itemTitle ?? undefined)
        : seasonData.show.title
      : (itemTitle ?? item.id);
  const backLink =
    seasonId && seasonData ? (
      <button
        type="button"
        aria-label={strings.detail.backToSeason(seasonData.season.season_number)}
        onClick={() => void navigate({ to: "/season/$id", params: { id: seasonId } })}
        className="inline-flex items-center gap-1.5 text-label-md text-on-surface-variant transition-colors hover:text-accent-sea-glass"
      >
        <ArrowLeft className="h-3.5 w-3.5" aria-hidden="true" />
        {strings.detail.backToSeason(seasonData.season.season_number)}
      </button>
    ) : null;

  // Pre-play playback hint — video items only, and only once the item is
  // probed; null otherwise so an empty chips row is never rendered.
  const playbackBadge =
    item.album_id == null && technical?.summary ? (
      <PlaybackModeBadge summary={technical.summary} />
    ) : null;
  const hasChips = Boolean(playbackBadge) || item.genres.length > 0;

  return (
    <div className="pb-8">
      <DetailHero
        posterUrl={heroPoster}
        backdropUrl={heroBackdrop}
        title={heroTitle}
        tagline={item.tagline}
        meta={[
          showRating
            ? strings.detail.yearAndRating(effectiveYear, item.content_rating)
            : effectiveYear !== null
              ? String(effectiveYear)
              : null,
          runtimeMinutes ? strings.detail.runtime(runtimeMinutes) : null,
        ]
          .filter(Boolean)
          .join(" · ")}
        badge={
          item.needs_review || item.has_overrides ? (
            <>
              {item.needs_review && (
                <Badge variant="warning">{strings.detail.needsReviewBadge}</Badge>
              )}
              {item.has_overrides && (
                <Badge variant="outline">{strings.detail.customized}</Badge>
              )}
            </>
          ) : undefined
        }
        chips={
          hasChips ? (
            <>
              {playbackBadge}
              <GenreChips genres={item.genres} />
            </>
          ) : undefined
        }
        actions={
          <>
            <Button
              variant="accent"
              className="gap-2"
              onClick={() => {
                // The Resume button hands the saved position to the player as
                // a launch hint — opening the player must resume, not depend
                // on a second round-trip that can disagree with the row.
                if (resume) setPlaybackLaunch(item.id, resume.positionSeconds, resume.durationSeconds);
                void navigate({ to: "/player/$id", params: { id: item.id } });
              }}
            >
              <Play className="h-4 w-4 fill-current" aria-hidden="true" />
              {typeof progress === "number" && progress > 0 ? strings.detail.resume : strings.detail.play}
            </Button>
            {/* Watch together — video items only (music tracks can't
                be watched in a shared session server-side). */}
            {item.album_id == null && <WatchTogetherButton itemId={item.id} />}
            {/* Subtitle picker — movie/TV libraries only (a loose song has no
                album, so the library type is the honest gate); download is a
                user action, playback selection stays in the player. */}
            {canHaveSubtitles && (
              <>
                <Button
                  variant="outline"
                  className="gap-2"
                  onClick={() => setSubtitlesOpen(true)}
                >
                  <Captions className="h-4 w-4" aria-hidden="true" />
                  {strings.subtitles.heading}
                </Button>
                <Button
                  variant="outline"
                  className="gap-2"
                  onClick={() => setDownloadOpen(true)}
                >
                  <Download className="h-4 w-4" aria-hidden="true" />
                  {strings.downloads.title}
                </Button>
                <SubtitlePickerDialog
                  itemId={item.id}
                  itemTitle={heroTitle}
                  itemFps={technical?.summary?.video_frame_rate ?? null}
                  open={subtitlesOpen}
                  onClose={() => setSubtitlesOpen(false)}
                />
                {downloadOpen && (
                  <DownloadDialog item={item} onClose={() => setDownloadOpen(false)} />
                )}
              </>
            )}
            <FavoriteButton item={item} />
            {item.season_id == null && <AddToCollectionButton targetKind="item" targetId={item.id} />}
            {/* Trailer sits in the actions row, next to Play. */}
            <TrailersSection trailers={item.trailers} />
            {/* Art picker + metadata editor — admin-only: both write metadata
                overrides, which the server refuses for non-admins. Every item,
                not just movies: episodes carry stills/overrides. */}
            {isAdmin && (
              <>
                <Button
                  variant="outline"
                  size="icon"
                  aria-label={strings.detail.editMetadata}
                  title={strings.detail.editMetadata}
                  onClick={() => setEditOpen(true)}
                >
                  <Pencil className="h-4 w-4" aria-hidden="true" />
                </Button>
                <MetadataEditDialog
                  itemId={item.id}
                  open={editOpen}
                  onClose={() => setEditOpen(false)}
                  itemTitle={itemDisplayTitle(item) ?? item.id}
                />
                <Button
                  variant="outline"
                  size="icon"
                  aria-label={strings.detail.artPickerButton}
                  title={strings.detail.artPickerButton}
                  onClick={() => setArtOpen(true)}
                >
                  <Image className="h-4 w-4" aria-hidden="true" />
                </Button>
                <ArtPickerDialog
                  itemId={item.id}
                  open={artOpen}
                  onClose={() => setArtOpen(false)}
                  itemTitle={itemDisplayTitle(item) ?? item.id}
                />
              </>
            )}
          </>
        }
        backLink={backLink}
      />

      <div className="mt-10 grid gap-10 md:grid-cols-3">
        <div className="space-y-8 md:col-span-2">
          {item.overview && (
            <section>
              <h2 className="text-headline-md font-headline-md text-on-surface">{strings.detail.overview}</h2>
              <p className="mt-3 max-w-prose text-body-lg leading-relaxed text-on-surface-variant">
                {item.overview}
              </p>
            </section>
          )}
          {item.cast.length > 0 && (
            <section>
              <h2 className="text-headline-md font-headline-md text-on-surface">{strings.detail.cast}</h2>
              <ul className="mt-4 grid grid-cols-2 gap-x-4 gap-y-5 sm:grid-cols-3">
                {visibleCast.map((person) => (
                  <CreditRow key={person.id} person={person} role={person.character_name} />
                ))}
              </ul>
              <ExpandToggle
                expanded={castExpanded}
                count={item.cast.length}
                limit={CAST_COLLAPSED}
                onToggle={() => setCastExpanded((value) => !value)}
              />
            </section>
          )}
          {item.crew.length > 0 && (
            <section>
              <h2 className="text-headline-md font-headline-md text-on-surface">{strings.detail.crew}</h2>
              <ul className="mt-4 grid grid-cols-2 gap-x-4 gap-y-5 sm:grid-cols-3">
                {visibleCrew.map((person) => (
                  <CreditRow key={person.id} person={person} role={person.job} />
                ))}
              </ul>
              <ExpandToggle
                expanded={crewExpanded}
                count={item.crew.length}
                limit={CREW_COLLAPSED}
                onToggle={() => setCrewExpanded((value) => !value)}
              />
            </section>
          )}
        </div>

        <ItemDetailSidebar item={item} technical={technical?.summary ?? null} year={effectiveYear} runtimeMinutes={runtimeMinutes} />
      </div>

      <RelatedItems
        title={strings.detail.related}
        items={related}
        onSelect={(relatedId) =>
          void navigate({ to: isEpisode ? "/show/$id" : "/item/$id", params: { id: relatedId } })
        }
      />
    </div>
  );
}
