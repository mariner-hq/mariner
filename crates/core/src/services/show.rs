//! Show service — TV show/season browsing.
//!
//! One business capability: the show-centric browse path (shows → seasons →
//! episodes). Episodes are ordinary `media_items` with `season_id` set; this
//! service resolves the show/season hierarchy over them and enriches episode
//! listings through the same batch path as every other item-returning surface.

use crate::domain::{LibraryId, SeasonId, ShowId, UserId};
use crate::models::error::ModelError;
use crate::models::media_item::{
    self, FindBySeasonIdPaginated, FindByShowIdPaginated, LibraryItemSort,
};
use crate::models::tv_season::{self, TvSeason};
use crate::models::tv_show::{self, TvShow};
use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::browse::{enrich_items, PaginatedItemsResult};
use crate::services::ServiceError;
use sqlx::SqlitePool;

/// A TV show paired with its episode count.
#[derive(Debug, Clone)]
pub struct ShowWithCount {
    /// The show row.
    pub show: TvShow,
    /// Number of linked episodes across all seasons of the show.
    pub episode_count: i64,
}

/// A show with its seasons and episode count — the show-detail shape.
#[derive(Debug, Clone)]
pub struct ShowDetail {
    /// The show row.
    pub show: TvShow,
    /// Seasons of the show, ordered by season number.
    pub seasons: Vec<TvSeason>,
    /// Number of linked episodes across all seasons.
    pub episode_count: i64,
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

    /// List shows — optionally filtered to one library — ordered by title,
    /// each with its episode count. `limit` caps the result before the
    /// episode-count batch so truncated rows are never counted or counted-
    /// then-dropped (related-shows rows on detail pages).
    /// `allowed` restricts the cross-library listing to the viewer's granted
    /// libraries (MAR-033) — `None` (admins) is unrestricted.
    pub async fn list_shows(
        &self,
        library_id: Option<LibraryId>,
        limit: Option<i64>,
        allowed: Option<&[LibraryId]>,
    ) -> Result<Vec<ShowWithCount>, ServiceError> {
        let shows = match library_id {
            Some(lib) => tv_show::find_by_library_id(&self.pool, lib).await?,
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
        let shows = match limit {
            Some(limit) if (limit as usize) < shows.len() => shows[..limit as usize].to_vec(),
            _ => shows,
        };
        let ids: Vec<ShowId> = shows.iter().map(|s| s.id.clone()).collect();
        let counts = media_item::counts_by_show_ids(&self.pool, &ids).await?;

        Ok(shows
            .into_iter()
            .map(|show| ShowWithCount {
                episode_count: counts.get(&show.id).copied().unwrap_or(0),
                show,
            })
            .collect())
    }

    /// List shows for a library, paginated and sorted, each with its episode count.
    ///
    /// `restriction` excludes shows whose content rating exceeds the user's
    /// maximum at the query layer, so the `/libraries/{id}/shows` surface
    /// honors parental controls just like the `kind:"tv"` browse listing.
    pub async fn list_shows_paginated(
        &self,
        library_id: LibraryId,
        sort: LibraryItemSort,
        offset: i64,
        limit: i64,
        restriction: Option<&crate::parental::ContentRestriction>,
    ) -> Result<(Vec<ShowWithCount>, i64), ServiceError> {
        let (shows, total) = tv_show::find_by_library_id_paginated(
            &self.pool,
            library_id,
            sort,
            offset,
            limit,
            restriction,
        )
        .await?;
        let ids: Vec<ShowId> = shows.iter().map(|s| s.id.clone()).collect();
        let counts = media_item::counts_by_show_ids(&self.pool, &ids).await?;

        Ok((
            shows
                .into_iter()
                .map(|show| ShowWithCount {
                    episode_count: counts.get(&show.id).copied().unwrap_or(0),
                    show,
                })
                .collect(),
            total,
        ))
    }

    /// Fetch a show with its seasons (ordered by season number) and episode
    /// count.
    ///
    /// Returns `ModelError::TvShowNotFound` for a nonexistent show.
    /// `restriction` makes the episode count reflect the items the user can
    /// actually see. `viewer`/`is_admin` enforce the MAR-033 grants model: an
    /// ungranted standard user gets the same 404 as a missing show.
    pub async fn get_show(
        &self,
        id: ShowId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<ShowDetail, ServiceError> {
        let show = tv_show::find_by_id(&self.pool, id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &show.library_id).await? {
                return Err(ModelError::TvShowNotFound(id.to_string()).into());
            }
        }
        let seasons = tv_season::find_by_show_id(&self.pool, id.clone()).await?;
        let episode_count = media_item::count_by_show_id(&self.pool, id, restriction).await?;
        Ok(ShowDetail {
            show,
            seasons,
            episode_count,
        })
    }

    /// Fetch a season with its parent show.
    ///
    /// Returns `ModelError::TvSeasonNotFound` for a nonexistent season.
    /// `viewer`/`is_admin` enforce the MAR-033 grants model (see [`Self::get_show`]).
    pub async fn get_season(
        &self,
        id: SeasonId,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<(TvSeason, TvShow), ServiceError> {
        let season = tv_season::find_by_id(&self.pool, id).await?;
        let show = tv_show::find_by_id(&self.pool, season.show_id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &show.library_id).await? {
                return Err(ModelError::TvSeasonNotFound(season.id.to_string()).into());
            }
        }
        Ok((season, show))
    }

    /// List every episode of a show (across all seasons), paginated and fully
    /// enriched, ordered by season number then episode number. `restriction`
    /// excludes restricted items at the query layer. `viewer`/`is_admin`
    /// enforce the MAR-033 grants model (see [`Self::get_show`]).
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
        })
    }

    /// List a season's episodes, paginated and fully enriched, ordered by
    /// episode number. `restriction` excludes restricted items at the query
    /// layer. `viewer`/`is_admin` enforce the MAR-033 grants model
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
        })
    }
}
