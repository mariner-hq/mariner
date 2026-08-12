//! Show service — TV show/season browsing (MAR-017, ADR-022/027).
//!
//! One business capability: the show-centric browse path (shows → seasons →
//! episodes). Episodes are ordinary `media_items` with `season_id` set; this
//! service resolves the show/season hierarchy over them and enriches episode
//! listings through the same batch path as every other item-returning surface.

use crate::domain::{LibraryId, SeasonId, ShowId};
use crate::models::media_item::{
    self, FindBySeasonIdPaginated, FindByShowIdPaginated, LibraryItemSort,
};
use crate::models::tv_season::{self, TvSeason};
use crate::models::tv_show::{self, TvShow};
use crate::parental::ContentRestriction;
use crate::services::browse::{enrich_items, PaginatedItemsResult};
use crate::services::ServiceError;
use crate::write_actor::WriteActorHandle;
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

/// Show capability: show/season listings and episode browsing (ADR-027).
#[derive(Clone)]
pub struct ShowService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl ShowService {
    /// Create a show service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// Attach the handle. Called from main.rs after AppState construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> &WriteActorHandle {
        self.write_actor
            .as_ref()
            .expect("write_actor not set — call with_write_actor() before any write")
    }

    /// List shows — optionally filtered to one library — ordered by title,
    /// each with its episode count.
    pub async fn list_shows(
        &self,
        library_id: Option<LibraryId>,
    ) -> Result<Vec<ShowWithCount>, ServiceError> {
        let shows = match library_id {
            Some(lib) => tv_show::find_by_library_id(&self.pool, lib).await?,
            None => tv_show::find_all(&self.pool).await?,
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
    pub async fn list_shows_paginated(
        &self,
        library_id: LibraryId,
        sort: LibraryItemSort,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<ShowWithCount>, i64), ServiceError> {
        let (shows, total) =
            tv_show::find_by_library_id_paginated(&self.pool, library_id, sort, offset, limit)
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
    /// `restriction` (MAR-034) makes the episode count reflect the items the
    /// user can actually see.
    pub async fn get_show(
        &self,
        id: ShowId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<ShowDetail, ServiceError> {
        let show = tv_show::find_by_id(&self.pool, id.clone()).await?;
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
    pub async fn get_season(&self, id: SeasonId) -> Result<(TvSeason, TvShow), ServiceError> {
        let season = tv_season::find_by_id(&self.pool, id).await?;
        let show = tv_show::find_by_id(&self.pool, season.show_id.clone()).await?;
        Ok((season, show))
    }

    /// List every episode of a show (across all seasons), paginated and fully
    /// enriched, ordered by season number then episode number. `restriction`
    /// (MAR-034) excludes restricted items at the query layer.
    pub async fn list_show_items(
        &self,
        show_id: ShowId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        tv_show::find_by_id(&self.pool, show_id.clone()).await?;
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
        let items = enrich_items(&self.pool, self.wa(), items).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }

    /// List a season's episodes, paginated and fully enriched, ordered by
    /// episode number. `restriction` (MAR-034) excludes restricted items at
    /// the query layer.
    pub async fn list_season_items(
        &self,
        season_id: SeasonId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        tv_season::find_by_id(&self.pool, season_id.clone()).await?;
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
        let items = enrich_items(&self.pool, self.wa(), items).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }
}
