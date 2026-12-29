//! Scheduled metadata and artwork refresh: due selection, provider fetch,
//! refresh-mode writes, per-row retry state, and the admin status summary.

use super::pool::ImagePrefetchOwner;
use super::*;
use crate::config::MetadataRefreshConfig;
use crate::services::ops::jobs::{JobContext, JobError, JobOutcome};
use crate::{ItemId, LibraryId, ShowId};
use mariner_db::models::metadata_refresh_state::{
    self, DueRefreshTarget, MetadataRefreshState, RefreshEntityType, RefreshProviderStats,
};
use mariner_providers::GatewayError;
use mariner_providers::gateway::Gateway;

/// Stable catalog kind for the scheduled refresh task.
pub const REFRESH_JOB_KIND: &str = "metadata_refresh";

#[derive(Debug, Default)]
struct RefreshCounts {
    refreshed: u64,
    skipped: u64,
    failed: u64,
}

/// One provider's configured cadence and current refresh-state totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataRefreshProviderStatus {
    pub provider: String,
    pub max_age_days: u32,
    pub tracked: i64,
    pub failed: i64,
    pub oldest_refreshed_at: Option<i64>,
    pub newest_refreshed_at: Option<i64>,
}

/// Admin-visible refresh status: enabled flag, per-provider cadence/state, and
/// the most recent refresh-state rows.
#[derive(Debug, Clone, PartialEq)]
pub struct MetadataRefreshStatus {
    pub enabled: bool,
    pub providers: Vec<MetadataRefreshProviderStatus>,
    pub recent: Vec<MetadataRefreshState>,
}

impl EnrichmentService {
    fn refresh_cutoffs(policy: &MetadataRefreshConfig, now: i64) -> Vec<(String, i64)> {
        policy
            .provider_max_age_days()
            .into_iter()
            .filter(|(_, days)| *days > 0)
            .map(|(provider, days)| {
                (
                    provider.to_owned(),
                    now.saturating_sub(i64::from(days) * 86_400),
                )
            })
            .collect()
    }

    /// Run one scheduled refresh pass. Per-row failures are persisted for
    /// retry and counted in the job summary; only systemic errors fail the job.
    pub async fn run_refresh_job(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let policy = self.current_refresh_policy();
        if !policy.enabled {
            return Ok(JobOutcome {
                summary: Some("disabled by configuration".to_owned()),
            });
        }
        let cutoffs = Self::refresh_cutoffs(&policy, ctx.now);
        if cutoffs.is_empty() {
            return Ok(JobOutcome {
                summary: Some("no provider refresh cadence configured".to_owned()),
            });
        }
        let gateway = self.gateway();
        let limit = policy.batch_size.clamp(1, 1000) as i64;
        let mut counts = RefreshCounts::default();

        let mut cursor: Option<String> = None;
        loop {
            if ctx.is_cancelled() {
                break;
            }
            let due = metadata_refresh_state::find_due_movies(
                self.pool(),
                ctx.now,
                &cutoffs,
                cursor.as_deref(),
                limit,
            )
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
            if due.is_empty() {
                break;
            }
            let batch_len = due.len();
            for target in due {
                cursor = Some(target.entity_id.clone());
                if ctx.is_cancelled() {
                    break;
                }
                self.refresh_one(
                    &gateway,
                    RefreshEntityType::Movie,
                    &target,
                    ctx.now,
                    &mut counts,
                )
                .await
                .map_err(|e| JobError::new(e.to_string()))?;
            }
            if batch_len < limit as usize || ctx.is_cancelled() {
                break;
            }
        }

        let mut cursor: Option<String> = None;
        loop {
            if ctx.is_cancelled() {
                break;
            }
            let due = metadata_refresh_state::find_due_shows(
                self.pool(),
                ctx.now,
                &cutoffs,
                cursor.as_deref(),
                limit,
            )
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
            if due.is_empty() {
                break;
            }
            let batch_len = due.len();
            for target in due {
                cursor = Some(target.entity_id.clone());
                if ctx.is_cancelled() {
                    break;
                }
                self.refresh_one(
                    &gateway,
                    RefreshEntityType::Show,
                    &target,
                    ctx.now,
                    &mut counts,
                )
                .await
                .map_err(|e| JobError::new(e.to_string()))?;
            }
            if batch_len < limit as usize || ctx.is_cancelled() {
                break;
            }
        }

        Ok(JobOutcome {
            summary: Some(format!(
                "refreshed {}, skipped {}, failed {}",
                counts.refreshed, counts.skipped, counts.failed
            )),
        })
    }

    async fn refresh_one(
        &self,
        gateway: &Gateway,
        entity_type: RefreshEntityType,
        target: &DueRefreshTarget,
        now: i64,
        counts: &mut RefreshCounts,
    ) -> Result<(), EnrichmentError> {
        let ticket = self
            .write_actor_handle()
            .match_ticket(&target.entity_id)
            .await;
        if entity_type == RefreshEntityType::Movie
            && !target.path.is_empty()
            && super::service::sidecar(&target.path).await?.is_some()
        {
            tracing::info!(
                entity_type = entity_type.as_str(),
                entity_id = %target.entity_id,
                path = %target.path,
                "metadata refresh skipped: NFO sidecar wins"
            );
            counts.skipped += 1;
            return Ok(());
        }
        let library_type = match entity_type {
            RefreshEntityType::Movie => LibraryType::Movie,
            RefreshEntityType::Show => LibraryType::Tv,
        };
        let library_id = match LibraryId::parse_str(&target.library_id) {
            Ok(id) => id,
            Err(error) => {
                self.record_refresh_failure(entity_type, target, &error.to_string(), now)
                    .await?;
                counts.failed += 1;
                return Ok(());
            }
        };
        let language = self.resolved_library_language(&library_id).await;
        let timeout = match entity_type {
            RefreshEntityType::Movie => self.per_item_timeout(),
            RefreshEntityType::Show => self.per_item_timeout().saturating_mul(4),
        };
        let fetched = tokio::time::timeout(
            timeout,
            gateway.fetch_provider_details_with_language(
                &target.provider,
                &target.provider_key,
                &library_type,
                &language,
            ),
        )
        .await;
        // The due list can predate an Apply, even if this fetch did not.
        // Check before recording failures as well as successful refreshes.
        let Ok(_lease) = ticket.commit().await else {
            counts.skipped += 1;
            return Ok(());
        };
        let current = match entity_type {
            RefreshEntityType::Movie => media_metadata::find_optional_by_media_item_id(
                self.pool(),
                ItemId::parse_str(&target.entity_id).map_err(ModelError::from)?,
            )
            .await?
            .map(|row| (row.provider, row.provider_id)),
            RefreshEntityType::Show => {
                let row = tv_show::find_by_id(
                    self.pool(),
                    ShowId::parse_str(&target.entity_id).map_err(ModelError::from)?,
                )
                .await?;
                Some((row.provider, row.provider_id))
            }
        };
        if !current.is_some_and(|(provider, key)| {
            provider.as_deref() == Some(&target.provider)
                && key.as_deref() == Some(&target.provider_key)
        }) {
            counts.skipped += 1;
            return Ok(());
        }
        let metadata = match fetched {
            Err(_) => {
                let error = format!("timed out after {}s", timeout.as_secs());
                self.record_refresh_failure(entity_type, target, &error, now)
                    .await?;
                counts.failed += 1;
                return Ok(());
            }
            Ok(Err(GatewayError::ProviderNotConfigured(_)))
            | Ok(Err(GatewayError::Exhausted))
            | Ok(Err(GatewayError::NoMatchProvider(_))) => {
                tracing::warn!(
                    entity_type = entity_type.as_str(),
                    entity_id = %target.entity_id,
                    provider = %target.provider,
                    "metadata refresh skipped: provider unavailable or cooling down"
                );
                counts.skipped += 1;
                return Ok(());
            }
            Ok(Err(error)) => {
                self.record_refresh_failure(entity_type, target, &error.to_string(), now)
                    .await?;
                counts.failed += 1;
                return Ok(());
            }
            Ok(Ok(metadata)) => metadata,
        };

        let wrote = match entity_type {
            RefreshEntityType::Movie => {
                let item_id = match ItemId::parse_str(&target.entity_id) {
                    Ok(id) => id,
                    Err(error) => {
                        self.record_refresh_failure(entity_type, target, &error.to_string(), now)
                            .await?;
                        counts.failed += 1;
                        return Ok(());
                    }
                };
                let (tx, rx) = oneshot::channel();
                if let Err(error) = self
                    .write_actor_handle()
                    .send_low(WriteCommand::EnrichItemFull {
                        item_id: item_id.clone(),
                        library_id,
                        metadata,
                        library_type: LibraryType::Movie,
                        needs_review: false,
                        refresh: true,
                        reply: tx,
                    })
                    .await
                {
                    self.record_refresh_failure(entity_type, target, &error.to_string(), now)
                        .await?;
                    counts.failed += 1;
                    return Ok(());
                }
                match rx.await {
                    Ok(Ok(result)) => {
                        let wrote = result.items_written > 0;
                        if wrote {
                            self.record_refresh_success(entity_type, target, now)
                                .await?;
                            self.spawn_image_prefetch(ImagePrefetchOwner::Item(item_id));
                        }
                        wrote
                    }
                    Ok(Err(error)) => {
                        self.record_refresh_failure(entity_type, target, &error.to_string(), now)
                            .await?;
                        counts.failed += 1;
                        return Ok(());
                    }
                    Err(_) => {
                        self.record_refresh_failure(
                            entity_type,
                            target,
                            "write actor disconnected",
                            now,
                        )
                        .await?;
                        counts.failed += 1;
                        return Ok(());
                    }
                }
            }
            RefreshEntityType::Show => {
                let show_id = match ShowId::parse_str(&target.entity_id) {
                    Ok(id) => id,
                    Err(error) => {
                        self.record_refresh_failure(entity_type, target, &error.to_string(), now)
                            .await?;
                        counts.failed += 1;
                        return Ok(());
                    }
                };
                match self
                    .write_actor_handle()
                    .enrich_checked_show(
                        show_id.clone(),
                        library_id,
                        metadata,
                        true,
                        Some(self.checked_episodes(&show_id).await?),
                    )
                    .await
                {
                    Ok(result) => {
                        let wrote = result.shows_updated > 0;
                        if wrote {
                            self.record_refresh_success(entity_type, target, now)
                                .await?;
                            self.spawn_image_prefetch(ImagePrefetchOwner::Show(show_id));
                        }
                        wrote
                    }
                    Err(error) => {
                        self.record_refresh_failure(entity_type, target, &error.to_string(), now)
                            .await?;
                        counts.failed += 1;
                        return Ok(());
                    }
                }
            }
        };

        if wrote {
            counts.refreshed += 1;
        } else {
            counts.skipped += 1;
        }
        Ok(())
    }

    async fn record_refresh_success(
        &self,
        entity_type: RefreshEntityType,
        target: &DueRefreshTarget,
        now: i64,
    ) -> Result<(), EnrichmentError> {
        let (tx, rx) = oneshot::channel();
        self.write_actor_handle()
            .send_low(WriteCommand::RecordMetadataRefreshSuccess {
                entity_type,
                entity_id: target.entity_id.clone(),
                provider: target.provider.to_ascii_lowercase(),
                provider_key: target.provider_key.clone(),
                now,
                reply: tx,
            })
            .await
            .map_err(|e| {
                EnrichmentError::Provider(ProviderError::ProviderFailure(format!(
                    "write actor not available: {e}"
                )))
            })?;
        match rx.await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(EnrichmentError::Repository(ModelError::DatabaseError(
                error.to_string(),
            ))),
            Err(_) => Err(EnrichmentError::Provider(ProviderError::ProviderFailure(
                "write actor disconnected".into(),
            ))),
        }
    }

    async fn record_refresh_failure(
        &self,
        entity_type: RefreshEntityType,
        target: &DueRefreshTarget,
        error: &str,
        now: i64,
    ) -> Result<(), EnrichmentError> {
        tracing::warn!(
            entity_type = entity_type.as_str(),
            entity_id = %target.entity_id,
            provider = %target.provider,
            error,
            "metadata refresh row failed"
        );
        let (tx, rx) = oneshot::channel();
        self.write_actor_handle()
            .send_low(WriteCommand::RecordMetadataRefreshFailure {
                entity_type,
                entity_id: target.entity_id.clone(),
                provider: target.provider.to_ascii_lowercase(),
                provider_key: target.provider_key.clone(),
                error: error.to_owned(),
                now,
                reply: tx,
            })
            .await
            .map_err(|e| {
                EnrichmentError::Provider(ProviderError::ProviderFailure(format!(
                    "write actor not available: {e}"
                )))
            })?;
        match rx.await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(EnrichmentError::Repository(ModelError::DatabaseError(
                error.to_string(),
            ))),
            Err(_) => Err(EnrichmentError::Provider(ProviderError::ProviderFailure(
                "write actor disconnected".into(),
            ))),
        }
    }

    /// Snapshot for the admin refresh-status endpoint.
    pub async fn refresh_status(&self) -> Result<MetadataRefreshStatus, EnrichmentError> {
        let policy = self.current_refresh_policy();
        let stats = metadata_refresh_state::provider_stats(self.pool()).await?;
        let mut providers = Vec::new();
        for (provider, max_age_days) in policy.provider_max_age_days() {
            let stat = stats
                .iter()
                .find(|s: &&RefreshProviderStats| s.provider.eq_ignore_ascii_case(provider));
            providers.push(MetadataRefreshProviderStatus {
                provider: provider.to_owned(),
                max_age_days,
                tracked: stat.map(|s| s.tracked).unwrap_or(0),
                failed: stat.map(|s| s.failed).unwrap_or(0),
                oldest_refreshed_at: stat.and_then(|s| s.oldest_refreshed_at),
                newest_refreshed_at: stat.and_then(|s| s.newest_refreshed_at),
            });
        }
        let recent = metadata_refresh_state::list_recent(self.pool(), 100).await?;
        Ok(MetadataRefreshStatus {
            enabled: policy.enabled,
            providers,
            recent,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ScheduledTaskId;
    use crate::services::{CancelToken, JobContext, JobOrigin, ProgressReporter};
    use crate::test_support;
    use async_trait::async_trait;
    use mariner_db::models::metadata_override::{self, ApplyOverride};
    use mariner_db::models::{media_image, media_metadata, tv_season, tv_show};
    use mariner_providers::{
        MatchProvider, ProviderEpisode, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
        ProviderSeason,
    };
    use sqlx::SqlitePool;
    use std::sync::Arc;

    struct RefreshStub {
        title: String,
        seasons: Vec<ProviderSeason>,
        fail: bool,
    }

    impl RefreshStub {
        fn movie(title: &str) -> Self {
            Self {
                title: title.to_owned(),
                seasons: Vec::new(),
                fail: false,
            }
        }

        fn show(title: &str, seasons: Vec<ProviderSeason>) -> Self {
            Self {
                title: title.to_owned(),
                seasons,
                fail: false,
            }
        }

        fn failing() -> Self {
            Self {
                title: String::new(),
                seasons: Vec::new(),
                fail: true,
            }
        }
    }

    #[async_trait]
    impl MatchProvider for RefreshStub {
        fn name(&self) -> &'static str {
            "tmdb"
        }

        async fn search(
            &self,
            _query: &str,
            _library_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(Vec::new())
        }

        async fn fetch_details(
            &self,
            provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            if self.fail {
                return Err(ProviderError::ProviderFailure("boom".into()));
            }
            let media_type = if self.seasons.is_empty() {
                ProviderMediaType::Movie
            } else {
                ProviderMediaType::Tv
            };
            Ok(ProviderMetadata {
                provider_id: provider_id.to_owned(),
                title: self.title.clone(),
                media_type,
                provider: "tmdb".into(),
                franchise_id: self.seasons.is_empty().then(|| "10".to_owned()),
                poster_url: Some("https://example.test/poster.jpg".into()),
                seasons: self.seasons.clone(),
                ..Default::default()
            })
        }
    }

    fn refresh_ctx(now: i64) -> JobContext {
        JobContext {
            origin: JobOrigin::Scheduled(ScheduledTaskId::new()),
            subject: None,
            config: serde_json::json!({}),
            now,
            progress: ProgressReporter::noop(),
            cancel: CancelToken::new(),
        }
    }

    fn policy() -> MetadataRefreshConfig {
        MetadataRefreshConfig {
            enabled: true,
            tmdb_max_age_days: 150,
            tvdb_max_age_days: 0,
            tvmaze_max_age_days: 0,
            batch_size: 10,
        }
    }

    async fn service(
        pool: SqlitePool,
        handle: WriteActorHandle,
        provider: Arc<dyn MatchProvider>,
    ) -> EnrichmentService {
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![provider.clone()])
            .with_match_providers(LibraryType::Tv, vec![provider]);
        EnrichmentService::new_for_test(pool, gateway, EventBus::new(), handle)
            .await
            .with_per_item_timeout(5)
            .with_refresh_config(policy())
    }

    #[tokio::test]
    async fn refresh_updates_verified_movie_preserves_override_and_nfo() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "Movies", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item(&handle, &lib.id, "/movies/a.mkv").await;
        let nfo_item = test_support::seed_media_item(&handle, &lib.id, "/movies/nfo.mkv").await;
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &handle,
            &media_metadata::NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Old Title")
                .provider(Some("tmdb".into()))
                .provider_id(Some("tmdb-movie-1".into()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("metadata"),
        )
        .await
        .expect("insert metadata");
        test_support::insert_media_metadata(
            &handle,
            &media_metadata::NewMediaMetadata::builder()
                .media_item_id(nfo_item.id.clone())
                .title("NFO Title")
                .provider(Some("nfo".into()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("nfo metadata"),
        )
        .await
        .expect("insert nfo metadata");
        metadata_override::apply_override(
            &handle,
            &pool,
            &ApplyOverride {
                media_item_id: item.id.clone(),
                field_name: "title".into(),
                override_value: "User Title".into(),
            },
        )
        .await
        .expect("override");

        let service = service(
            pool.clone(),
            handle.clone(),
            Arc::new(RefreshStub::movie("Refreshed Title")),
        )
        .await;
        let now = t + 1;
        let outcome = service
            .run_refresh_job(refresh_ctx(now))
            .await
            .expect("refresh job");
        assert_eq!(
            outcome.summary.as_deref(),
            Some("refreshed 1, skipped 0, failed 0")
        );

        let metadata = media_metadata::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("metadata");
        assert_eq!(metadata.title, "Refreshed Title");
        let franchise: Option<String> =
            sqlx::query_scalar("SELECT franchise_id FROM media_metadata WHERE media_item_id = ?")
                .bind(&item.id)
                .fetch_one(&pool)
                .await
                .expect("refreshed membership");
        assert_eq!(franchise.as_deref(), Some("10"));
        assert_eq!(
            metadata.poster_url.as_deref(),
            Some("https://example.test/poster.jpg")
        );
        let overrides = metadata_override::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("overrides");
        assert_eq!(overrides.len(), 1);
        assert_eq!(overrides[0].override_value, "User Title");
        let nfo = media_metadata::find_by_media_item_id(&pool, nfo_item.id.clone())
            .await
            .expect("nfo metadata");
        assert_eq!(nfo.title, "NFO Title");
        let state = metadata_refresh_state::find_by_entity(
            &pool,
            RefreshEntityType::Movie,
            &item.id.to_string(),
        )
        .await
        .expect("state query")
        .expect("state");
        assert_eq!(state.last_success_at, Some(now));
        assert_eq!(state.provider, "tmdb");

        let fresh = service
            .run_refresh_job(refresh_ctx(now + 60))
            .await
            .expect("fresh run");
        assert_eq!(
            fresh.summary.as_deref(),
            Some("refreshed 0, skipped 0, failed 0")
        );

        let later = now + 151 * 86_400;
        let due = service
            .run_refresh_job(refresh_ctx(later))
            .await
            .expect("due run");
        assert_eq!(
            due.summary.as_deref(),
            Some("refreshed 1, skipped 0, failed 0")
        );
        let state = metadata_refresh_state::find_by_entity(
            &pool,
            RefreshEntityType::Movie,
            &item.id.to_string(),
        )
        .await
        .expect("state query")
        .expect("state");
        assert_eq!(state.last_success_at, Some(later));
    }

    #[tokio::test]
    async fn refresh_updates_verified_episode_but_preserves_nfo_episode() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();
        let show = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Show".into(),
                provider_id: Some("tmdb-tv-1".into()),
                provider: Some("tmdb".into()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("show");
        let season = test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("season");
        let ep1 = test_support::seed_media_item_with(
            &handle,
            &lib.id,
            "/tv/s1e1.mkv",
            test_support::SeedMediaItemOptions {
                season_id: Some(season.id.clone()),
                episode_number: Some(1),
                ..Default::default()
            },
        )
        .await;
        let ep2 = test_support::seed_media_item_with(
            &handle,
            &lib.id,
            "/tv/s1e2.mkv",
            test_support::SeedMediaItemOptions {
                season_id: Some(season.id.clone()),
                episode_number: Some(2),
                ..Default::default()
            },
        )
        .await;
        for (ep, provider, title) in [(&ep1, "tmdb", "Old Ep"), (&ep2, "nfo", "NFO Ep")] {
            test_support::insert_media_metadata(
                &handle,
                &media_metadata::NewMediaMetadata::builder()
                    .media_item_id(ep.id.clone())
                    .title(title)
                    .provider(Some(provider.into()))
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .expect("episode metadata"),
            )
            .await
            .expect("insert episode metadata");
        }
        let seasons = vec![ProviderSeason {
            season_number: 1,
            name: Some("Season 1".into()),
            episodes: vec![
                ProviderEpisode {
                    season_number: 1,
                    episode_number: 1,
                    name: Some("New Ep".into()),
                    provider_id: Some("parent-episode".into()),
                    still_url: Some("https://example.test/parent.jpg".into()),
                    ..Default::default()
                },
                ProviderEpisode {
                    season_number: 1,
                    episode_number: 2,
                    name: Some("Provider Should Not Win".into()),
                    still_url: Some("https://example.test/nfo-still.jpg".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }];
        let service = service(
            pool.clone(),
            handle.clone(),
            Arc::new(RefreshStub::show("Refreshed Show", seasons)),
        )
        .await;
        let now = t + 1;
        let unlinked = test_support::seed_media_item(&handle, &lib.id, "/tv/Show.S01E01.mkv").await;
        test_support::seed_media_metadata(&handle, &unlinked.id, "Original").await;
        let before = media_metadata::find_by_media_item_id(&pool, unlinked.id.clone())
            .await
            .unwrap();
        let conflict = service
            .apply_provider_metadata(unlinked.id.clone(), "tmdb", "tmdb-tv-2")
            .await
            .unwrap_err();
        assert!(
            conflict.to_string().contains("Apply the match on the show"),
            "{conflict}"
        );
        let error = service
            .apply_provider_metadata(ep1.id.clone(), "tmdb", "tmdb-tv-2")
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("Apply the match on the show"),
            "{error}"
        );
        assert_eq!(
            media_metadata::find_by_media_item_id(&pool, ep1.id.clone())
                .await
                .unwrap()
                .title,
            "Old Ep"
        );
        let outcome = service
            .run_refresh_job(refresh_ctx(now))
            .await
            .expect("refresh job");
        assert_eq!(
            outcome.summary.as_deref(),
            Some("refreshed 1, skipped 0, failed 0")
        );
        let updated_show = tv_show::find_by_id(&pool, show.id.clone())
            .await
            .expect("show");
        assert_eq!(
            media_item::find_by_id(&pool, unlinked.id.clone())
                .await
                .unwrap(),
            unlinked
        );
        assert_eq!(
            media_metadata::find_by_media_item_id(&pool, unlinked.id)
                .await
                .unwrap(),
            before
        );
        assert!(updated_show.poster_url.is_some());
        let ep1_meta = media_metadata::find_by_media_item_id(&pool, ep1.id.clone())
            .await
            .expect("ep1 metadata");
        assert_eq!(ep1_meta.title, "New Ep");
        let ids = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Episode,
            ep1.id.as_str(),
        )
        .await
        .unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0].provider_key, "parent-episode");
        let stills = media_image::find_by_item_id(&pool, ep1.id.clone())
            .await
            .unwrap();
        assert_eq!(stills.len(), 1);
        assert_eq!(stills[0].url, "https://example.test/parent.jpg");
        let ep2_meta = media_metadata::find_by_media_item_id(&pool, ep2.id.clone())
            .await
            .expect("ep2 metadata");
        assert_eq!(ep2_meta.title, "NFO Ep");
        assert!(
            media_image::find_by_item_id(&pool, ep2.id.clone())
                .await
                .expect("ep2 images")
                .is_empty(),
            "refresh must not add provider artwork rows to a preserved NFO episode"
        );
        let state = metadata_refresh_state::find_by_entity(
            &pool,
            RefreshEntityType::Show,
            &show.id.to_string(),
        )
        .await
        .expect("state query")
        .expect("state");
        assert_eq!(state.last_success_at, Some(now));
    }

    #[tokio::test]
    async fn failed_refresh_records_backoff_and_retries_when_due() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "Movies", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item(&handle, &lib.id, "/movies/fail.mkv").await;
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &handle,
            &media_metadata::NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Old")
                .provider(Some("tmdb".into()))
                .provider_id(Some("tmdb-movie-1".into()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("metadata"),
        )
        .await
        .expect("insert metadata");
        let service = service(
            pool.clone(),
            handle.clone(),
            Arc::new(RefreshStub::failing()),
        )
        .await;
        let now = t + 1;
        let outcome = service
            .run_refresh_job(refresh_ctx(now))
            .await
            .expect("refresh job");
        assert_eq!(
            outcome.summary.as_deref(),
            Some("refreshed 0, skipped 0, failed 1")
        );
        let state = metadata_refresh_state::find_by_entity(
            &pool,
            RefreshEntityType::Movie,
            &item.id.to_string(),
        )
        .await
        .expect("state query")
        .expect("state");
        assert_eq!(state.attempt_count, 1);
        assert_eq!(state.last_success_at, None);
        assert!(
            state
                .last_error
                .as_deref()
                .is_some_and(|e| e.contains("boom"))
        );
        assert_eq!(state.next_attempt_at, Some(now + 3600));

        let early = service
            .run_refresh_job(refresh_ctx(now + 60))
            .await
            .expect("early run");
        assert_eq!(
            early.summary.as_deref(),
            Some("refreshed 0, skipped 0, failed 0")
        );

        let mut retry_at = now + 3601;
        for (expected_attempt, backoff_hours) in [(2, 2), (3, 4), (4, 8), (5, 16), (6, 16)] {
            let retry = service
                .run_refresh_job(refresh_ctx(retry_at))
                .await
                .expect("retry run");
            assert_eq!(
                retry.summary.as_deref(),
                Some("refreshed 0, skipped 0, failed 1")
            );
            let state = metadata_refresh_state::find_by_entity(
                &pool,
                RefreshEntityType::Movie,
                &item.id.to_string(),
            )
            .await
            .expect("state query")
            .expect("state");
            assert_eq!(state.attempt_count, expected_attempt);
            let next = retry_at + backoff_hours * 3600;
            assert_eq!(state.next_attempt_at, Some(next));
            retry_at = next;
        }
    }

    #[tokio::test]
    async fn refresh_skips_a_movie_with_an_nfo_sidecar() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "Movies", LibraryType::Movie, "").await;
        let dir = tempfile::TempDir::new().expect("temp dir");
        let media_path = dir.path().join("Sidecar (2020).mkv");
        let item =
            test_support::seed_media_item(&handle, &lib.id, &media_path.to_string_lossy()).await;
        let nfo_path = mariner_providers::nfo_path_for(&media_path);
        std::fs::write(
            &nfo_path,
            "<?xml version=\"1.0\"?><movie><title>NFO Edit</title></movie>",
        )
        .expect("write nfo");
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &handle,
            &media_metadata::NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Provider Title")
                .provider(Some("tmdb".into()))
                .provider_id(Some("tmdb-movie-1".into()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("metadata"),
        )
        .await
        .expect("insert metadata");
        let service = service(
            pool.clone(),
            handle.clone(),
            Arc::new(RefreshStub::movie("Provider Would Win")),
        )
        .await;
        let outcome = service
            .run_refresh_job(refresh_ctx(t + 1))
            .await
            .expect("refresh job");
        assert_eq!(
            outcome.summary.as_deref(),
            Some("refreshed 0, skipped 1, failed 0")
        );
        let meta = media_metadata::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("metadata");
        assert_eq!(meta.title, "Provider Title");
    }
}
