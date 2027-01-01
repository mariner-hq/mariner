//! Show service — TV show/season browsing.
//!
//! Episodes are `media_items` with `season_id` set; this service resolves the
//! show/season hierarchy and enriches listings like every other item surface.

use crate::parental::ContentRestriction;
use crate::services::ServiceError;
use crate::services::access;
use crate::services::browse::{PaginatedItemsResult, enrich_item_summaries};
use crate::{LibraryId, SeasonId, ShowId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item::{self, FindByShowIdPaginated};
use mariner_db::models::person::{self, AggregatedCast, AggregatedCrew};
use mariner_db::models::trailer::{self, Trailer};
use mariner_db::models::tv_season::{self, TvSeason};
use mariner_db::models::tv_show::{self, TvShow};
use mariner_db::models::{Company, Genre, company, genre};
use sqlx::SqlitePool;

#[derive(Debug, Clone)]
pub struct ShowDetail {
    pub show: TvShow,
    /// Seasons, ordered by season number.
    pub seasons: Vec<TvSeason>,
    /// Cast deduped by person, most episode appearances first.
    pub cast: Vec<AggregatedCast>,
    /// Crew aggregated across episodes, deduped by person + job.
    pub crew: Vec<AggregatedCrew>,
    pub trailers: Vec<Trailer>,
    /// Distinct companies aggregated from the show's episodes.
    pub companies: Vec<Company>,
    /// Distinct genres aggregated from the show's episodes.
    pub genres: Vec<Genre>,
    /// Any present episode still needs human review (the best-effort badge).
    pub needs_review: bool,
    /// Localized show display fields.
    pub translations: mariner_db::models::metadata_translation::TranslationMap,
    /// Localized season display fields keyed by season id.
    pub season_translations: std::collections::HashMap<
        SeasonId,
        mariner_db::models::metadata_translation::TranslationMap,
    >,
    /// Display-only localized person names keyed by person id.
    pub person_translations:
        std::collections::HashMap<String, mariner_db::models::metadata_translation::TranslationMap>,
}

#[derive(Debug, Clone)]
pub struct SeasonDetail {
    pub season: TvSeason,
    pub show: TvShow,
    /// Cast aggregated across the season's episodes.
    pub cast: Vec<AggregatedCast>,
    pub crew: Vec<AggregatedCrew>,
    pub trailers: Vec<Trailer>,
    pub genres: Vec<Genre>,
    pub needs_review: bool,
    /// Localized season display fields.
    pub translations: mariner_db::models::metadata_translation::TranslationMap,
    /// Localized parent-show display fields (the summary title on episode pages).
    pub show_translations: mariner_db::models::metadata_translation::TranslationMap,
    /// Display-only localized person names keyed by person id.
    pub person_translations:
        std::collections::HashMap<String, mariner_db::models::metadata_translation::TranslationMap>,
}

#[derive(Clone)]
pub struct ShowService {
    pool: SqlitePool,
}

pub struct SeasonPage {
    pub offset: i64,
    pub limit: i64,
    pub presentable_only: bool,
}

impl ShowService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// List shows ordered by title, optionally filtered to one library. `limit`
    /// caps before processing; `allowed` restricts a standard user to granted
    /// libraries.
    pub async fn list_shows(
        &self,
        library_id: Option<LibraryId>,
        limit: Option<i64>,
        allowed: Option<&[LibraryId]>,
    ) -> Result<Vec<TvShow>, ServiceError> {
        let shows = match library_id {
            Some(lib) => {
                let shows = tv_show::find_by_library_id(&self.pool, lib).await?;
                let ids: Vec<_> = shows.iter().map(|show| show.id.clone()).collect();
                let presentable = tv_show::presentable_show_ids(&self.pool, &ids).await?;
                shows
                    .into_iter()
                    .filter(|show| presentable.contains(&show.id))
                    .collect()
            }
            None => {
                // Push the cap into SQL when admin-only; grant filtering needs the
                // full list first, then a truncate afterwards.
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

    /// Batch load localized show translations for listing DTO selection.
    pub async fn translations_for_shows(
        &self,
        shows: &[TvShow],
    ) -> Result<
        std::collections::HashMap<ShowId, mariner_db::models::metadata_translation::TranslationMap>,
        ServiceError,
    > {
        let ids: Vec<String> = shows.iter().map(|s| s.id.to_string()).collect();
        let map =
            mariner_db::models::metadata_translation::find_for_entities(&self.pool, "show", &ids)
                .await?;
        Ok(map
            .into_iter()
            .filter_map(|(id, tr)| ShowId::parse_str(&id).ok().map(|id| (id, tr)))
            .collect())
    }

    /// Batch load localized season translations.
    pub async fn translations_for_seasons(
        &self,
        seasons: &[TvSeason],
    ) -> Result<
        std::collections::HashMap<
            SeasonId,
            mariner_db::models::metadata_translation::TranslationMap,
        >,
        ServiceError,
    > {
        let ids: Vec<String> = seasons.iter().map(|s| s.id.to_string()).collect();
        let map =
            mariner_db::models::metadata_translation::find_for_entities(&self.pool, "season", &ids)
                .await?;
        Ok(map
            .into_iter()
            .filter_map(|(id, tr)| SeasonId::parse_str(&id).ok().map(|id| (id, tr)))
            .collect())
    }

    /// Fetch a show with its seasons. An ungranted viewer gets the same
    /// `TvShowNotFound` 404 as a nonexistent show.
    pub async fn get_show(
        &self,
        id: ShowId,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<ShowDetail, ServiceError> {
        let show = tv_show::find_by_id(&self.pool, id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer
            && !access::can_access_library(&self.pool, is_admin, viewer, &show.library_id).await?
        {
            return Err(ModelError::TvShowNotFound(id.to_string()).into());
        }
        // Serialise these small indexed reads to stay within the two-connection
        // budget; a seven-way join would monopolise the shared pool.
        let seasons = tv_season::find_by_show_id(&self.pool, id.clone()).await?;
        let cast = person::find_aggregated_cast_for_show(&self.pool, id.clone()).await?;
        let crew = person::find_aggregated_crew_for_show(&self.pool, id.clone()).await?;
        let trailers = trailer::find_by_show_id(&self.pool, id.clone()).await?;
        let companies = company::find_companies_for_show(&self.pool, id.clone()).await?;
        let genres = genre::find_genres_for_show(&self.pool, id.clone()).await?;
        let needs_review = tv_show::needs_review(&self.pool, show.id.clone()).await?;
        let translations = mariner_db::models::metadata_translation::find_for_entity(
            &self.pool,
            "show",
            id.as_str(),
        )
        .await?;
        let season_ids: Vec<String> = seasons.iter().map(|s| s.id.to_string()).collect();
        let season_translations: std::collections::HashMap<
            SeasonId,
            mariner_db::models::metadata_translation::TranslationMap,
        > = mariner_db::models::metadata_translation::find_for_entities(
            &self.pool,
            "season",
            &season_ids,
        )
        .await?
        .into_iter()
        .filter_map(|(id, tr)| SeasonId::parse_str(&id).ok().map(|id| (id, tr)))
        .collect();
        let mut person_ids: Vec<String> = cast
            .iter()
            .map(|c| c.person_id.to_string())
            .chain(crew.iter().map(|c| c.person_id.to_string()))
            .collect();
        person_ids.sort();
        person_ids.dedup();
        let person_translations =
            mariner_db::models::person_translation::find_for_persons(&self.pool, &person_ids)
                .await?;
        Ok(ShowDetail {
            show,
            seasons,
            cast,
            crew,
            trailers,
            companies,
            genres,
            needs_review,
            translations,
            season_translations,
            person_translations,
        })
    }

    /// Fetch a season with its parent show and cast/crew rollup. Same grants
    /// rule as [`Self::get_show`], with `TvSeasonNotFound` as the 404.
    pub async fn get_season(
        &self,
        id: SeasonId,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<SeasonDetail, ServiceError> {
        let season = tv_season::find_by_id(&self.pool, id.clone()).await?;
        let show = tv_show::find_by_id(&self.pool, season.show_id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer
            && !access::can_access_library(&self.pool, is_admin, viewer, &show.library_id).await?
        {
            return Err(ModelError::TvSeasonNotFound(season.id.to_string()).into());
        }
        // Sequential for the same read-budget reason as `get_show`.
        let cast = person::find_aggregated_cast_for_season(&self.pool, id.clone()).await?;
        let crew = person::find_aggregated_crew_for_season(&self.pool, id.clone()).await?;
        let trailers = trailer::find_by_season_id(&self.pool, id.clone()).await?;
        let genres = genre::find_genres_for_season(&self.pool, id.clone()).await?;
        let needs_review = tv_season::needs_review(&self.pool, season.id.clone()).await?;
        let translations = mariner_db::models::metadata_translation::find_for_entity(
            &self.pool,
            "season",
            id.as_str(),
        )
        .await?;
        let show_translations = mariner_db::models::metadata_translation::find_for_entity(
            &self.pool,
            "show",
            show.id.as_str(),
        )
        .await?;
        let mut person_ids: Vec<String> = cast
            .iter()
            .map(|c| c.person_id.to_string())
            .chain(crew.iter().map(|c| c.person_id.to_string()))
            .collect();
        person_ids.sort();
        person_ids.dedup();
        let person_translations =
            mariner_db::models::person_translation::find_for_persons(&self.pool, &person_ids)
                .await?;
        Ok(SeasonDetail {
            season,
            show,
            cast,
            crew,
            trailers,
            genres,
            needs_review,
            translations,
            show_translations,
            person_translations,
        })
    }

    /// Every episode of a show (all seasons), paginated, enriched and ordered by
    /// season then episode. Same grants rule as [`Self::get_show`].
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
        if let Some(viewer) = &viewer
            && !access::can_access_library(&self.pool, is_admin, viewer, &show.library_id).await?
        {
            return Err(ModelError::TvShowNotFound(show_id.to_string()).into());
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
        let items = enrich_item_summaries(&self.pool, items, viewer).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
            next_cursor: None,
        })
    }

    /// A season's episodes, paginated, enriched and ordered by episode number.
    /// Same grants rule as [`Self::get_show`].
    pub async fn list_season_items(
        &self,
        season_id: SeasonId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        self.list_season_page(
            season_id,
            SeasonPage {
                offset,
                limit,
                presentable_only: false,
            },
            restriction,
            viewer,
            is_admin,
        )
        .await
    }

    pub async fn list_season_page(
        &self,
        season_id: SeasonId,
        page: SeasonPage,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        let SeasonPage {
            offset,
            limit,
            presentable_only,
        } = page;
        let season = tv_season::find_by_id(&self.pool, season_id.clone()).await?;
        let show = tv_show::find_by_id(&self.pool, season.show_id.clone()).await?;
        if let Some(viewer) = &viewer
            && !access::can_access_library(&self.pool, is_admin, viewer, &show.library_id).await?
        {
            return Err(ModelError::TvSeasonNotFound(season_id.to_string()).into());
        }
        let listing = media_item::SeasonItems {
            season_id: &season_id,
            restriction,
            presentable_only,
        };
        let total = listing.count(&self.pool).await?;
        let items = listing.page(&self.pool, offset, limit).await?;
        let items = enrich_item_summaries(&self.pool, items, viewer).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
            next_cursor: None,
        })
    }

    /// The library a show belongs to, for scope checks that need no detail
    /// rollup. `TvShowNotFound` for a missing show.
    pub async fn library_id_for_show(&self, id: ShowId) -> Result<LibraryId, ServiceError> {
        Ok(tv_show::find_by_id(&self.pool, id).await?.library_id)
    }

    /// The library a season's show belongs to, for scope checks.
    pub async fn library_id_for_season(&self, id: SeasonId) -> Result<LibraryId, ServiceError> {
        let season = tv_season::find_by_id(&self.pool, id).await?;
        Ok(tv_show::find_by_id(&self.pool, season.show_id)
            .await?
            .library_id)
    }
}
