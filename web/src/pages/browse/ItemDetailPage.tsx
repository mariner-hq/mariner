import { useEffect, useState } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Captions, Download, Image, Pencil, Play, Wrench } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { AddToCollectionButton } from "@/components/collections/AddToCollectionButton";
import { DownloadDialog } from "@/components/downloads/DownloadDialog";
import { usePosterPin } from "@/components/media/PosterHoverProvider";
import { useCurrentUser } from "@/hooks/use-auth";
import { useShowRating } from "@/features/profile/hooks/use-show-rating";
import { useEpisodeArt } from "@/hooks/use-episode-poster";
import { useItem, useProgressMap, useRelatedItems, useRelatedShows, useResumeRow, useSeason, useTechnicalInfo } from "@/hooks/use-items";
import { useLibrary } from "@/hooks/use-libraries";
import { entryPosterCard } from "@/lib/library-item";
import { itemDisplayTitle } from "@/lib/item-title";
import type { PosterCardData } from "@/components/media/PosterCard";
import { ArtPickerDialog } from "./components/ArtPickerDialog";
import { MetadataEditDialog } from "./components/MetadataEditDialog";
import { ResolveMetadataDialog } from "@/components/admin/ResolveMetadataDialog";
import { browseKeys, homeKeys, itemKeys } from "@/lib/query-keys";
import { DetailHero } from "./components/DetailHero";
import { DetailHeroSkeleton } from "./components/DetailHeroSkeleton";
import { GenreChips } from "./components/GenreChips";
import { ItemDetailSidebar } from "./components/ItemDetailSidebar";
import { PlaybackModeBadge } from "./components/PlaybackModeBadge";
import { TrailersSection } from "./components/TrailersSection";
import { WatchTogetherButton } from "@/features/party/components/WatchTogetherButton";
import { SubtitlePickerDialog } from "@/features/subtitles/components/SubtitlePickerDialog";
import { CAST_COLLAPSED, CREW_COLLAPSED, CreditRow, ExpandToggle, FavoriteButton } from "./components/ItemDetailShared";
import { RelatedItems } from "./components/RelatedItems";
import { crewRole, extractYear } from "@/lib/format";
import { setPlaybackLaunch } from "@/features/player/lib/playback-launch";
import { useMusicPlayback } from "@/features/player/hooks/use-music-playback";
import { strings } from "@/lib/strings";

export function ItemDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/item/$id" });
  const navigate = useNavigate();
  const musicPlayback = useMusicPlayback();
  const { data: item, isLoading } = useItem(id);
  // The library type is authoritative for "can this item have subtitles?" —
  // album/track numbers are unreliable and songs have no video tracks.
  const { data: library } = useLibrary(item?.library_id ?? "");
  const canHaveSubtitles = library?.type === "movie" || library?.type === "tv";
  const isMusic = library?.type === "music";
  const { data: currentUser } = useCurrentUser();
  const showRating = useShowRating();
  // Art curation and per-field metadata overrides are admin-only (the server refuses both).
  const isAdmin = currentUser?.is_admin === true;
  const progressMap = useProgressMap();
  const { data: technical } = useTechnicalInfo(id);
  const { related: relatedItems } = useRelatedItems(item, library?.type, currentUser?.profile);
  // Episodes recommend shows; the containing show is excluded (resolved via its season).
  const { data: seasonData } = useSeason(item?.season_id ?? "");
  const { related: relatedShows } = useRelatedShows(
    item?.season_id ? item.library_id : "",
    seasonData?.show.id ?? "",
  );
  const [castExpanded, setCastExpanded] = useState(false);
  const [crewExpanded, setCrewExpanded] = useState(false);
  const [artOpen, setArtOpen] = useState(false);
  const [editOpen, setEditOpen] = useState(false);
  const [resolveOpen, setResolveOpen] = useState(false);
  const queryClient = useQueryClient();
  const [subtitlesOpen, setSubtitlesOpen] = useState(false);
  const [downloadOpen, setDownloadOpen] = useState(false);
  const pinPoster = usePosterPin();
  // The continue-watching row powers the Resume launch hint; called unconditionally
  // because hooks must not follow early returns.
  const resume = useResumeRow(item?.id ?? "");

  // The item's own art is always the ambient backdrop here — card hovers in the
  // related row must not repaint it. Missing art falls back to season, then show.
  const { poster: heroPoster, backdrop: heroBackdrop } = useEpisodeArt(item ?? {});
  useEffect(() => {
    pinPoster(heroPoster);
    return () => pinPoster(null);
  }, [pinPoster, heroPoster]);

  if (isLoading) {
    return <DetailHeroSkeleton chips actions={4} body />;
  }

  if (!item) {
    return (
      <EmptyState title={strings.detail.notFound} body={strings.detail.notFoundBody} />
    );
  }

  // Runtime comes from the probe, not the metadata value — the file is the truth.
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
  // Episodes lead with the show anchor (matching the player), never a bare title.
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

  // Pre-play hint: video items only, once probed; null keeps the chips row empty.
  const playbackBadge =
    canHaveSubtitles && technical?.summary ? (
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
              disabled={item.missing_since != null}
              onClick={() => {
                // Hand the saved position to the player as a launch hint, so opening
                // resumes without a round-trip that could disagree with the row.
                if (resume) setPlaybackLaunch(item.id, resume.positionSeconds, resume.durationSeconds);
                if (isMusic && musicPlayback) {
                  musicPlayback.play([item.id], 0, Boolean(resume));
                  return;
                }
                void navigate({ to: "/player/$id", params: { id: item.id } });
              }}
            >
              <Play className="h-4 w-4 fill-current" aria-hidden="true" />
              {typeof progress === "number" && progress > 0 ? strings.detail.resume : strings.detail.play}
            </Button>
            {/* Watch together — video items only (music tracks can't join a shared session). */}
            {canHaveSubtitles && item.missing_since == null && <WatchTogetherButton itemId={item.id} />}
            <TrailersSection trailers={item.trailers} />
            <div className="detail-tools flex flex-wrap items-center gap-2">
            <FavoriteButton item={item} />
            {item.season_id == null && <AddToCollectionButton targetKind="item" targetId={item.id} />}
            {/* Movie/TV libraries only (a loose song has no album). Download is a user
                action; playback selection stays in the player. */}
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
            {/* Admin-only: both write metadata overrides the server refuses for
                non-admins. Episodes carry stills/overrides too, not just movies. */}
            {isAdmin && (
              <>
                {!isEpisode && library?.type === "movie" && (
                  <>
                    <Button
                      variant="outline"
                      size="icon"
                      aria-label={strings.admin.healthReal.fixMetadata}
                      title={strings.admin.healthReal.fixMetadata}
                      onClick={() => setResolveOpen(true)}
                    >
                      <Wrench className="h-4 w-4" aria-hidden="true" />
                    </Button>
                    {resolveOpen && (
                      <ResolveMetadataDialog
                        item={{
                          id: item.id,
                          label: heroTitle,
                          kind: "item",
                          libraryType: "movie",
                        }}
                        onApplied={() => {
                          void queryClient.invalidateQueries({
                            queryKey: itemKeys.detail(item.id),
                          });
                          void queryClient.invalidateQueries({
                            queryKey: itemKeys.metadata(item.id),
                          });
                          void queryClient.invalidateQueries({ queryKey: itemKeys.searchAll });
                          void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
                          void queryClient.invalidateQueries({ queryKey: browseKeys.all });
                        }}
                        onClose={() => setResolveOpen(false)}
                      />
                    )}
                  </>
                )}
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
            </div>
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
                  <CreditRow key={person.id} person={person} role={crewRole(person.job)} />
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
