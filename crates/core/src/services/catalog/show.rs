//! Show service — TV show/season browsing.
//!
//! One business capability: the show-centric browse path (shows → seasons →
//! episodes). Episodes are ordinary `media_items` with `season_id` set; this
//! service resolves the show/season hierarchy over them and enriches episode
//! listings through the same batch path as every other item-returning surface.

use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::browse::{enrich_items, PaginatedItemsResult};
use crate::services::ServiceError;
use crate::{LibraryId, SeasonId, ShowId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item::{self, FindBySeasonIdPaginated, FindByShowIdPaginated};
use mariner_db::models::person::{self, AggregatedCast, AggregatedCrew};
use mariner_db::models::trailer::{self, Trailer};
use mariner_db::models::tv_season::{self, TvSeason};
use mariner_db::models::tv_show::{self, TvShow};
use mariner_db::models::{company, genre, Company, Genre};
use sqlx::SqlitePool;

/// A show with its seasons — the show-detail shape.
#[derive(Debug, Clone)]
pub struct ShowDetail {
    /// The show row.
    pub show: TvShow,
    /// Seasons of the show, ordered by season number.
    pub seasons: Vec<TvSeason>,
    /// Cast aggregated across every episode (deduped by person, ordered by
    /// episode-appearance count) — the read-only rollup of the episode credits.
    pub cast: Vec<AggregatedCast>,
    /// Crew aggregated across every episode (deduped by person + job).
    pub crew: Vec<AggregatedCrew>,
    /// Show-level trailers.
    pub trailers: Vec<Trailer>,
    /// Companies aggregated from the show's episodes (distinct).
    pub companies: Vec<Company>,
    /// Genres aggregated from the show's episodes (distinct).
    pub genres: Vec<Genre>,
    /// Whether any present episode still needs human review — drives
    /// the best-effort-match badge.
    pub needs_review: bool,
}

/// A season with its parent show — the season-detail shape.
#[derive(Debug, Clone)]
pub struct SeasonDetail {
    /// The season row.
    pub season: TvSeason,
    /// The parent show row.
    pub show: TvShow,
    /// Cast aggregated across the season's episodes.
    pub cast: Vec<AggregatedCast>,
    /// Crew aggregated across the season's episodes.
    pub crew: Vec<AggregatedCrew>,
    /// Season-level trailers.
    pub trailers: Vec<Trailer>,
    /// Genres aggregated from the season's episodes (distinct).
    pub genres: Vec<Genre>,
    /// Whether any present episode still needs human review.
    pub needs_review: bool,
}

/// Show capability: the show/season browse path.
#[derive(Clone)]
pub struct ShowService {
    pool: SqlitePool,
}

impl ShowService {
    /// Create a show service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// List shows — optionally filtered to one library — ordered by title.
    /// `limit` caps the result before any further processing so truncated rows
    /// are never counted (related-shows rows on detail pages).
    /// `allowed` restricts the cross-library listing to the viewer's granted
    /// libraries — `None` (admins) is unrestricted.
    pub async fn list_shows(
        &self,
        library_id: Option<LibraryId>,
        limit: Option<i64>,
        allowed: Option<&[LibraryId]>,
    ) -> Result<Vec<TvShow>, ServiceError> {
        let shows = match library_id {
            Some(lib) => {
                let shows = tv_show::find_by_library_id(&self.pool, lib).await?;
                // `find_by_library_id` is shared with scan/enrichment, so the
                // presentability filter is applied here for the listing path.
                let ids: Vec<_> = shows.iter().map(|show| show.id.clone()).collect();
                let presentable = tv_show::presentable_show_ids(&self.pool, &ids).await?;
                shows
                    .into_iter()
                    .filter(|show| presentable.contains(&show.id))
                    .collect()
            }
            None => {
                // Admins with a limit get the cap pushed into SQL (no full
                // table transfer); the grant-filtered path must load first,
                // then filter, then truncate.
                let shows = match (allowed, limit) {
                    (None, Some(limit)) => tv_show::find_all_limited(&self.pool, limit).await?,
                    _ => tv_show::find_all(&self.pool).await?,
                };
                match allowed {
                    Some(allowed) if !allowed.is_empty() => shows
                        .into_iter()
                        .filter(|s| allowed.iter().any(|id| id == &s.library_id))
                        .collect(),
                    Some(_) => Vec::new(), // a standard user with no grants sees nothing
                    None => shows,
                }
            }
        };
        match limit {
            Some(limit) if (limit as usize) < shows.len() => Ok(shows[..limit as usize].to_vec()),
            _ => Ok(shows),
        }
    }

    /// Fetch a show with its seasons (ordered by season number).
    ///
    /// Returns `ModelError::TvShowNotFound` for a nonexistent show.
    /// `viewer`/`is_admin` enforce the grants model: an
    /// ungranted standard user gets the same 404 as a missing show.
    pub async fn get_show(
        &self,
        id: ShowId,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<ShowDetail, ServiceError> {
        let show = tv_show::find_by_id(&self.pool, id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &show.library_id).await? {
                return Err(ModelError::TvShowNotFound(id.to_string()).into());
            }
        }
        // Keep this page within the two-connection read budget. A seven-way
        // join would monopolise the shared pool; these are small indexed reads,
        // so serialising them costs little and keeps concurrent pages moving.
        let seasons = tv_season::find_by_show_id(&self.pool, id.clone()).await?;
        let cast = person::find_aggregated_cast_for_show(&self.pool, id.clone()).await?;
        let crew = person::find_aggregated_crew_for_show(&self.pool, id.clone()).await?;
        let trailers = trailer::find_by_show_id(&self.pool, id.clone()).await?;
        let companies = company::find_companies_for_show(&self.pool, id.clone()).await?;
        let genres = genre::find_genres_for_show(&self.pool, id.clone()).await?;
        let needs_review = tv_show::needs_review(&self.pool, show.id.clone()).await?;
        Ok(ShowDetail {
            show,
            seasons,
            cast,
            crew,
            trailers,
            companies,
            genres,
            needs_review,
        })
    }

    /// Fetch a season with its parent show, plus the season's aggregated
    /// cast/crew rollup.
    ///
    /// Returns `ModelError::TvSeasonNotFound` for a nonexistent season.
    /// `viewer`/`is_admin` enforce the grants model (see [`Self::get_show`]).
    pub async fn get_season(
        &self,
        id: SeasonId,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<SeasonDetail, ServiceError> {
        let season = tv_season::find_by_id(&self.pool, id.clone()).await?;
        let show = tv_show::find_by_id(&self.pool, season.show_id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &show.library_id).await? {
                return Err(ModelError::TvSeasonNotFound(season.id.to_string()).into());
            }
        }
        // Sequential for the same read-budget reason as `get_show`.
        let cast = person::find_aggregated_cast_for_season(&self.pool, id.clone()).await?;
        let crew = person::find_aggregated_crew_for_season(&self.pool, id.clone()).await?;
        let trailers = trailer::find_by_season_id(&self.pool, id.clone()).await?;
        let genres = genre::find_genres_for_season(&self.pool, id.clone()).await?;
        let needs_review = tv_season::needs_review(&self.pool, season.id.clone()).await?;
        Ok(SeasonDetail {
            season,
            show,
            cast,
            crew,
            trailers,
            genres,
            needs_review,
        })
    }

    /// List every episode of a show (across all seasons), paginated and fully
    /// enriched, ordered by season number then episode number. `restriction`
    /// excludes restricted items at the query layer. `viewer`/`is_admin`
    /// enforce the grants model (see [`Self::get_show`]).
    pub async fn list_show_items(
        &self,
        show_id: ShowId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        let show = tv_show::find_by_id(&self.pool, show_id.clone()).await?;
        if let Some(viewer) = &viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &show.library_id).await? {
                return Err(ModelError::TvShowNotFound(show_id.to_string()).into());
            }
        }
        let total = media_item::count_by_show_id(&self.pool, show_id.clone(), restriction).await?;
        let items = media_item::find_by_show_id_paginated(
            &self.pool,
            &FindByShowIdPaginated {
                show_id,
                offset,
                limit,
            },
            restriction,
        )
        .await?;
        let items = enrich_items(&self.pool, items, viewer).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
            next_cursor: None,
        })
    }

    /// List a season's episodes, paginated and fully enriched, ordered by
    /// episode number. `restriction` excludes restricted items at the query
    /// layer. `viewer`/`is_admin` enforce the grants model
    /// (see [`Self::get_show`]).
    pub async fn list_season_items(
        &self,
        season_id: SeasonId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        let season = tv_season::find_by_id(&self.pool, season_id.clone()).await?;
        let show = tv_show::find_by_id(&self.pool, season.show_id.clone()).await?;
        if let Some(viewer) = &viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &show.library_id).await? {
                return Err(ModelError::TvSeasonNotFound(season_id.to_string()).into());
            }
        }
        let total =
            media_item::count_by_season_id(&self.pool, season_id.clone(), restriction).await?;
        let items = media_item::find_by_season_id_paginated(
            &self.pool,
            &FindBySeasonIdPaginated {
                season_id,
                offset,
                limit,
            },
            restriction,
        )
        .await?;
        let items = enrich_items(&self.pool, items, viewer).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
            next_cursor: None,
        })
    }

    /// The library a show belongs to, without building the full detail
    /// rollup. Used for scope checks (e.g. guest artwork) that only need the
    /// owning library. `TvShowNotFound` for a missing show.
    pub async fn library_id_for_show(&self, id: ShowId) -> Result<LibraryId, ServiceError> {
        Ok(tv_show::find_by_id(&self.pool, id).await?.library_id)
    }

    /// The library a season's parent show belongs to, without the detail
    /// rollup. `TvSeasonNotFound` for a missing season.
    pub async fn library_id_for_season(&self, id: SeasonId) -> Result<LibraryId, ServiceError> {
        let season = tv_season::find_by_id(&self.pool, id).await?;
        Ok(tv_show::find_by_id(&self.pool, season.show_id)
            .await?
            .library_id)
    }
}
