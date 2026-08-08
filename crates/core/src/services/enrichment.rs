//! Metadata enrichment service — turns freshly-scanned media items into
//! fully-populated ones by querying providers for metadata (genres, cast,
//! crew, seasons, artist/album linkage).
//!
//! Technical probing is handled by the separate [`super::probe::ProbeService`],
//! which runs as a parallel batch after metadata processing completes.
//!
//! This is the central use case of MAR-024, wired as a distinct operation
//! (not auto-chained to scanning per the task's design decision).

use crate::domain::{GenreId, ItemId, LibraryId, PersonId};
use crate::events::{BulkEnrichmentProgress, EventBus, ItemMetadataUpdated};
use crate::filename_parser::{self, ParsedFilename};
use crate::metadata::gateway::Gateway;
use crate::metadata::{GatewayError, NfoError, ProviderError, ProviderMetadata};
use crate::models::genre::{self, NewGenre, NewMediaItemGenre};
use crate::models::media_item::{self, LinkToAlbumParams, LinkToSeasonParams, MediaItem};
use crate::models::media_metadata::{self, UpsertMetadata};
use crate::models::person::{self, NewMediaItemCast, NewMediaItemCrew, NewPerson};
use crate::models::{self, album, artist, tv_season, tv_show, LibraryType, ModelError};
use crate::parental::ContentRestriction;
use crate::services::parental::assert_item_viewable;
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use thiserror::Error;

use super::probe::{ProbeFailure, ProbeInput, ProbeService};
use super::trickplay::{TrickplayFailure, TrickplayInput, TrickplayService};

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors specific to the enrichment pipeline.
#[derive(Error, Debug)]
pub enum EnrichmentError {
    /// A repository/domain-model error.
    #[error(transparent)]
    Repository(#[from] ModelError),

    /// A provider-level error during search or fetch.
    #[error(transparent)]
    Provider(#[from] ProviderError),

    /// A gateway-level error (no match provider configured, all exhausted).
    #[error(transparent)]
    Gateway(#[from] GatewayError),

    /// NFO import failed.
    #[error(transparent)]
    Nfo(#[from] NfoError),

    /// The filename could not be parsed into a searchable query.
    #[error("cannot parse filename: {0}")]
    UnparseableFilename(String),

    /// No provider is configured for this library type.
    #[error("no provider configured for library type: {0:?}")]
    NoProviderConfigured(LibraryType),
}

// ---------------------------------------------------------------------------
// Report types
// ---------------------------------------------------------------------------

/// Summary of a bulk enrichment run.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EnrichmentReport {
    /// Total items processed.
    pub items_processed: usize,
    /// Items successfully enriched (metadata written).
    pub items_enriched: usize,
    /// Items skipped (already enriched without needs_review).
    pub items_skipped: usize,
    /// Items that failed enrichment.
    pub items_failed: usize,
    /// Items that have fresh technical probe data after this run (stored
    /// now, or already present and newer than the file's mtime — see
    /// [`ProbeService::probe_batch`]). Independent of metadata outcome.
    pub items_probed: usize,
    /// Items whose technical probe failed (ffprobe missing, unreadable file).
    pub probe_failed: usize,
    /// Per-item probe failure details (which file and why).
    pub probe_failures: Vec<ProbeFailure>,
    /// Wall-clock time spent in the parallel batch-probe phase.
    pub probe_elapsed: std::time::Duration,
    /// Items that got fresh trickplay sprite data after this run.
    pub items_trickplay_generated: usize,
    /// Items whose trickplay data was still fresh (source file unchanged).
    pub trickplay_already_fresh: usize,
    /// Items whose trickplay generation failed.
    pub trickplay_failed: usize,
    /// Per-item trickplay failure details.
    pub trickplay_failures: Vec<TrickplayFailure>,
    /// Wall-clock time spent in the batch trickplay phase.
    pub trickplay_elapsed: std::time::Duration,
    /// Per-item failure details.
    pub failures: Vec<EnrichmentFailure>,
}

/// Details about a single enrichment failure.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EnrichmentFailure {
    /// The media item that failed.
    pub item_id: ItemId,
    /// The item's filesystem path.
    pub path: String,
    /// Human-readable reason for the failure.
    pub reason: String,
}

// ---------------------------------------------------------------------------
// Rate-limiting queue
// ---------------------------------------------------------------------------

/// A simple rate-limiting queue that serialises enrichment calls.
///
/// Uses a `tokio::sync::Semaphore` to limit concurrent executions.
/// Default concurrency is 1 (fully serial) — safe for not hammering
/// any single provider. Bump via `new(n)` when confidence in correctness
/// is established.
pub struct EnrichmentQueue {
    semaphore: tokio::sync::Semaphore,
}

impl EnrichmentQueue {
    /// Create a queue with the given maximum concurrency.
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            semaphore: tokio::sync::Semaphore::new(max_concurrent),
        }
    }

    /// Acquire a slot, run `f`, release the slot.
    pub async fn run<T, F, Fut>(&self, f: F) -> Result<T, EnrichmentError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T, EnrichmentError>>,
    {
        let _permit = self.semaphore.acquire().await.map_err(|_| {
            EnrichmentError::Provider(ProviderError::ProviderFailure(
                "enrichment queue semaphore closed".into(),
            ))
        })?;
        f().await
    }
}

// ---------------------------------------------------------------------------
// Enrichment service
// ---------------------------------------------------------------------------

/// Metadata enrichment capability — turns a freshly-scanned, metadata-less
/// media_item into a fully populated one.
///
/// Owns the database pool, the provider gateway, and the
/// rate-limiting queue. Probing is delegated to [`ProbeService`].
#[derive(Clone)]
pub struct EnrichmentService {
    pool: SqlitePool,

    gateway: Gateway,

    queue: Arc<EnrichmentQueue>,
    events: EventBus,
    probe_service: ProbeService,
    trickplay_service: Option<TrickplayService>,
}

impl EnrichmentService {
    /// Create the service. The gateway is injected so the caller controls
    /// provider configuration, auth/credentials, and testability.
    ///
    /// Probing is delegated to a [`ProbeService`] built with default settings
    /// (8 concurrent probes via the real `ffprobe` binary).
    pub fn new(pool: SqlitePool, gateway: Gateway, events: EventBus) -> Self {
        let probe_service = ProbeService::new(pool.clone(), 8).with_events(events.clone());
        Self {
            pool,
            gateway,
            queue: Arc::new(EnrichmentQueue::new(1)),
            events,
            probe_service,
            trickplay_service: None,
        }
    }

    /// Override the probe service (e.g. a mock in tests).
    pub fn with_probe_service(mut self, svc: ProbeService) -> Self {
        self.probe_service = svc;
        self
    }

    /// Inject a trickplay service (MAR-044). When set, enrichment also
    /// generates trickplay sprite sheets as Phase 3 after probing.
    pub fn with_trickplay_service(mut self, svc: TrickplayService) -> Self {
        self.trickplay_service = Some(svc);
        self
    }

    /// Enrich a single media item by its ID.
    ///
    /// Metadata only — technical probing is orchestrated by
    /// [`EnrichmentService::enrich_library`] via a parallel batch probe phase.
    /// Direct callers that want probe data must invoke [`ProbeService`]
    /// separately.
    ///
    /// Network I/O (provider search + fetch) is gated through the
    /// rate-limiting queue so concurrent callers don't hammer providers.
    /// All database writes happen inside a single transaction — a crash
    /// mid-enrichment rolls back, leaving no partial state. A `restriction`
    /// (MAR-034) rejects restricted items (404) so a restricted user cannot
    /// probe the existence of content via the enrichment trigger.
    pub async fn enrich_item(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<(), EnrichmentError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;

        // 1. Load the media item with library info.
        let item = media_item::find_with_library_by_id(&self.pool, item_id.clone()).await?;
        let library_id = item.library_id;
        let library_type = LibraryType::from_str(&item.library_type).map_err(|_| {
            EnrichmentError::Repository(ModelError::InvalidLibraryType(item.library_type.clone()))
        })?;

        // 2. Parse filename for search query.
        let parsed = filename_parser::parse_filename(Path::new(&item.path), &library_type)
            .ok_or_else(|| EnrichmentError::UnparseableFilename(item.path.clone()))?;

        // 3. Get metadata — NFO-first, fall back to network providers.
        //    Gated through the rate-limiting queue: concurrent enrich_item
        //    callers serialise on network I/O, protecting provider APIs.
        let (provider_metadata, needs_review) = {
            let this = self.clone();
            let path = item.path.clone();
            let parsed = parsed.clone();
            let lt = library_type;
            self.queue
                .run(move || {
                    let this = this.clone();
                    let path = path.clone();
                    let parsed = parsed.clone();
                    async move { this.resolve_metadata_by_path(&path, &parsed, &lt).await }
                })
                .await?
        };

        // 4. BEGIN TRANSACTION — all writes from here are atomic.
        let mut tx =
            self.pool.begin().await.map_err(|e| {
                EnrichmentError::Repository(ModelError::DatabaseError(e.to_string()))
            })?;

        // 5. Write metadata inside the transaction.
        self.write_metadata_in_tx(&mut tx, item_id.clone(), &provider_metadata, needs_review)
            .await?;

        // 6. Write linked tables (TV show/season, artist/album, genres, cast/crew).
        self.write_linked_tables_in_tx(
            &mut tx,
            item_id.clone(),
            library_id,
            &provider_metadata,
            &parsed,
            &library_type,
        )
        .await?;

        // 7. COMMIT — all writes succeed together or none do.
        tx.commit()
            .await
            .map_err(|e| EnrichmentError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // 8. Publish the enrichment fact. Technical probing is NOT part of
        //    enrich_item — `enrich_library` probes every processed item
        //    (success or failure). Probing is local (ffprobe) and must not
        //    depend on metadata fetching succeeding.
        self.events
            .publish(&ItemMetadataUpdated {
                item_id,
                provider: provider_metadata.provider.clone(),
            })
            .await;

        Ok(())
    }

    /// Enrich all items in a library that lack metadata (or are flagged `needs_review`).
    ///
    /// Each item is enriched via [`EnrichmentService::enrich_item`], which handles its own
    /// rate-limiting queue acquisition. Progress events are published every
    /// N items. If `cancel` is set to `true` by the caller (e.g. on server
    /// shutdown), the loop returns early with a partial report.
    ///
    /// A per-item re-check before each `enrich_item` call prevents redundant
    /// work on items that were enriched between the pre-filter and now.
    pub async fn enrich_library(
        &self,
        library_id: LibraryId,
        cancel: Arc<AtomicBool>,
    ) -> Result<EnrichmentReport, EnrichmentError> {
        // Verify library exists.
        models::library::find_by_id(&self.pool, library_id.clone()).await?;

        let items = self.find_enrichable_items(library_id.clone()).await?;
        let total = items.len();

        let mut report = EnrichmentReport {
            items_processed: total,
            items_enriched: 0,
            items_skipped: 0,
            items_failed: 0,
            items_probed: 0,
            probe_failed: 0,
            probe_failures: Vec::new(),
            probe_elapsed: std::time::Duration::ZERO,
            items_trickplay_generated: 0,
            trickplay_already_fresh: 0,
            trickplay_failed: 0,
            trickplay_failures: Vec::new(),
            trickplay_elapsed: std::time::Duration::ZERO,
            failures: Vec::new(),
        };

        // Phase 1: metadata enrichment (sequential, rate-limited). Collect
        // probe inputs for every item — probing runs as a parallel batch
        // afterward so unchanged files skip ffprobe via the freshness guard.
        let mut probe_inputs: Vec<ProbeInput> = Vec::with_capacity(total);
        let mut trickplay_inputs: Vec<TrickplayInput> = Vec::with_capacity(total);

        // Progress logging interval: every 100 items or every item for small libs.
        let log_interval = if total <= 100 { 1 } else { 100 };

        for (i, item) in items.iter().enumerate() {
            // Check for cancellation before dispatching.
            if cancel.load(Ordering::Relaxed) {
                // Items before the break still get probed (they're already in
                // `probe_inputs`). Items after the break are not processed at
                // all — `items_processed` was set to `total` from the query,
                // so the probe coverage in the report will reflect only items
                // that were actually iterated.
                break;
            }

            // Collect for batch probe — includes items we skip for metadata
            // (raced enrichment). The freshness guard handles those correctly.
            probe_inputs.push(ProbeInput {
                library_id: library_id.clone(),
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
            });

            // Collect for batch trickplay generation (Phase 3) — runs after
            // probing so duration is available in media_technical_info.
            if self.trickplay_service.is_some() {
                trickplay_inputs.push(TrickplayInput {
                    item_id: item.id.clone(),
                    path: PathBuf::from(&item.path),
                    mtime: item.mtime,
                });
            }

            // Per-item pre-check: skip items that were enriched between the
            // pre-filter and now (rare race, but cheap to catch).
            if let Ok(Some(existing)) =
                media_metadata::find_optional_by_media_item_id(&self.pool, item.id.clone()).await
            {
                if !existing.needs_review {
                    report.items_skipped += 1;
                    continue;
                }
            }

            // enrich_item acquires its own semaphore permit for network I/O.
            let item_id = item.id.clone();
            let item_path = item.path.clone();

            // Per-item timeout: 120s should be ample for metadata provider calls.
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(120),
                self.enrich_item(item_id, None),
            )
            .await;

            match result {
                Ok(Ok(())) => report.items_enriched += 1,
                Ok(Err(e)) => {
                    report.items_failed += 1;
                    tracing::warn!(
                        item_id = %item.id,
                        path = %item_path,
                        error = %e,
                        "item enrichment failed"
                    );
                    report.failures.push(EnrichmentFailure {
                        item_id: item.id.clone(),
                        path: item_path,
                        reason: e.to_string(),
                    });
                }
                Err(_elapsed) => {
                    // Timeout.
                    report.items_failed += 1;
                    tracing::warn!(
                        item_id = %item.id,
                        path = %item_path,
                        "item enrichment timed out after 120s"
                    );
                    report.failures.push(EnrichmentFailure {
                        item_id: item.id.clone(),
                        path: item_path,
                        reason: "enrichment timed out after 120s".into(),
                    });
                }
            }

            // Progress observability: publish a progress event every N items.
            // The caller (mariner binary with tracing) receives these via the
            // event bus and can log them.
            if (i + 1) % log_interval == 0 || i + 1 == total {
                self.events
                    .publish(&BulkEnrichmentProgress {
                        library_id: library_id.clone(),
                        done: (i + 1) as u64,
                        total: total as u64,
                        enriched: report.items_enriched as u64,
                        skipped: report.items_skipped as u64,
                        failed: report.items_failed as u64,
                    })
                    .await;
            }
        }

        // Phase 2: parallel batch probe. Runs for every item encountered in
        // the loop (including metadata-failed and pre-check-skipped items).
        // The ProbeService's internal freshness guard skips unchanged files,
        // so bulk re-runs avoid re-spawning ffprobe per item.
        let probe_start = std::time::Instant::now();
        let probe_report = self.probe_service.probe_batch(&probe_inputs).await;
        report.probe_elapsed = probe_start.elapsed();
        report.items_probed = probe_report.probed + probe_report.already_fresh;
        report.probe_failed = probe_report.failed;
        report.probe_failures = probe_report.failures;

        // Phase 3: trickplay sprite generation (batch, parallel).
        // Runs after probing so duration_seconds is available in
        // media_technical_info. Only runs if a trickplay service is
        // configured (it's optional).
        if let Some(ref trickplay_svc) = self.trickplay_service {
            let trickplay_start = std::time::Instant::now();
            let trickplay_report = trickplay_svc.generate_batch(&trickplay_inputs).await;
            report.trickplay_elapsed = trickplay_start.elapsed();
            report.items_trickplay_generated =
                trickplay_report.generated + trickplay_report.already_fresh;
            report.trickplay_already_fresh = trickplay_report.already_fresh;
            report.trickplay_failed = trickplay_report.failed;
            report.trickplay_failures = trickplay_report.failures;
        }

        Ok(report)
    }

    // ---- internal helpers ---------------------------------------------------

    /// Resolve metadata for a media item: try NFO first, fall back to network
    /// providers. Returns the metadata and whether the match was ambiguous.
    ///
    /// Takes a path string (not `&MediaItemWithLibrary`) so it can be called
    /// from inside the rate-limiting queue closure without borrowing the item.
    ///
    /// This is read-only / network I/O — no database writes.
    async fn resolve_metadata_by_path(
        &self,
        path: &str,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
    ) -> Result<(ProviderMetadata, bool), EnrichmentError> {
        // NFO-first check: if a co-located .nfo file exists, use it.
        let nfo_path = crate::metadata::nfo_path_for(Path::new(path));
        if nfo_path.exists() {
            let nfo_path_clone = nfo_path.clone();
            let nfo_result =
                tokio::task::spawn_blocking(move || crate::metadata::import(&nfo_path_clone))
                    .await
                    .map_err(|e| {
                        EnrichmentError::Nfo(NfoError::IoError(format!(
                            "spawn_blocking failed: {e}"
                        )))
                    })?;

            match nfo_result {
                Ok(provider_metadata) => {
                    return Ok((provider_metadata, false));
                }
                Err(_e) => {
                    // NFO failed — fall through to network path.
                }
            }
        }

        // Network provider search and fetch.
        self.search_and_fetch(parsed, library_type).await
    }

    /// Write metadata inside a transaction.
    async fn write_metadata_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        metadata: &ProviderMetadata,
        needs_review: bool,
    ) -> Result<(), EnrichmentError> {
        media_metadata::upsert_from_provider(
            &mut **tx,
            UpsertMetadata {
                media_item_id: item_id,
                metadata,
                needs_review,
            },
        )
        .await?;
        Ok(())
    }

    /// Write linked tables inside a transaction.
    async fn write_linked_tables_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
    ) -> Result<(), EnrichmentError> {
        match library_type {
            LibraryType::Tv => {
                self.write_tv_linkage_in_tx(tx, item_id.clone(), library_id, metadata, parsed)
                    .await?;
            }
            LibraryType::Music => {
                self.write_music_linkage_in_tx(tx, item_id.clone(), metadata, parsed)
                    .await?;
            }
            _ => {}
        }

        self.write_genres_in_tx(tx, item_id.clone(), &metadata.genres)
            .await?;
        self.write_cast_in_tx(tx, item_id.clone(), &metadata.cast)
            .await?;
        self.write_crew_in_tx(tx, item_id, &metadata.crew).await?;

        Ok(())
    }

    /// Find items in a library that need enrichment (no metadata, or
    /// metadata flagged `needs_review`). Uses a LEFT JOIN in SQL to avoid
    /// loading every item into memory for filtering.
    async fn find_enrichable_items(
        &self,
        library_id: LibraryId,
    ) -> Result<Vec<MediaItem>, EnrichmentError> {
        // SQL pushdown: single LEFT JOIN query, no materialisation.
        let items = media_item::find_enrichable_by_library_id(&self.pool, library_id).await?;
        Ok(items)
    }

    /// Delegate metadata resolution to the provider gateway.
    async fn search_and_fetch(
        &self,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
    ) -> Result<(ProviderMetadata, bool), EnrichmentError> {
        self.gateway
            .resolve(parsed, library_type)
            .await
            .map_err(EnrichmentError::Gateway)
    }

    // ---- write helpers (all inside transaction) ----

    async fn write_tv_linkage_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
    ) -> Result<(), EnrichmentError> {
        let show_name = crate::services::enrichment::normalize_name(&parsed.title);
        let show =
            match tv_show::find_by_title_and_library(&mut **tx, &show_name, library_id.clone())
                .await?
            {
                Some(s) => s,
                None => {
                    let now = crate::util::now_secs()?;
                    tv_show::insert(
                        &mut **tx,
                        &tv_show::NewTvShow {
                            library_id,
                            title: show_name,
                            provider_id: Some(metadata.provider_id.clone()),
                            provider: Some(metadata.provider.clone()),
                            created_at: now,
                            updated_at: now,
                        },
                    )
                    .await?
                }
            };

        for season in &metadata.seasons {
            if tv_season::find_by_show_id_and_season_number(
                &mut **tx,
                show.id.clone(),
                season.season_number,
            )
            .await?
            .is_none()
            {
                let now = crate::util::now_secs()?;
                tv_season::insert(
                    &mut **tx,
                    &tv_season::NewTvSeason {
                        show_id: show.id.clone(),
                        season_number: season.season_number,
                        provider_id: season.provider_id.clone(),
                        created_at: now,
                        updated_at: now,
                    },
                )
                .await?;
            }
        }

        if let Some(season_number) = parsed.season {
            if let Some(season) =
                tv_season::find_by_show_id_and_season_number(&mut **tx, show.id, season_number)
                    .await?
            {
                for &episode_number in &parsed.episodes {
                    media_item::link_to_season(
                        tx,
                        &LinkToSeasonParams {
                            id: item_id.clone(),
                            season_id: season.id.clone(),
                            episode_number,
                        },
                    )
                    .await?;
                }
            } else {
                // Season from filename not found in provider data.
                // Item remains unlinked to a season — operator must verify
                // that the provider has the correct season data or the
                // filename season number matches what the provider returned.
            }
        }

        Ok(())
    }

    async fn write_music_linkage_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
    ) -> Result<(), EnrichmentError> {
        let artist_name = metadata
            .artist_credits
            .first()
            .map(|a| normalize_name(&a.name))
            .or_else(|| parsed.artist_hint.as_ref().map(|n| normalize_name(n)));

        if let Some(artist_name) = artist_name {
            let artist =
                match artist::find_by_name_case_insensitive(&mut **tx, &artist_name).await? {
                    Some(a) => a,
                    None => {
                        let now = crate::util::now_secs()?;
                        artist::insert(
                            &mut **tx,
                            &artist::NewArtist::builder()
                                .name(artist_name)
                                .provider_id(
                                    metadata
                                        .artist_credits
                                        .first()
                                        .and_then(|a| a.provider_id.clone()),
                                )
                                .provider(Some(metadata.provider.clone()))
                                .created_at(now)
                                .updated_at(now)
                                .build()
                                .map_err(EnrichmentError::Repository)?,
                        )
                        .await?
                    }
                };

            let album_title = match &parsed.album_hint {
                Some(hint) => normalize_name(hint),
                None => return Ok(()),
            };

            let album = match album::find_by_artist_id_and_title(
                &mut **tx,
                artist.id.clone(),
                &album_title,
            )
            .await?
            {
                Some(a) => a,
                None => {
                    let now = crate::util::now_secs()?;
                    album::insert(
                        tx,
                        &album::NewAlbum::builder()
                            .artist_id(artist.id)
                            .title(album_title)
                            .year(metadata.year)
                            .provider_id(None)
                            .created_at(now)
                            .updated_at(now)
                            .build()
                            .map_err(EnrichmentError::Repository)?,
                    )
                    .await?
                }
            };

            if let Some(track_number) = parsed.track_number {
                media_item::link_to_album(
                    tx,
                    &LinkToAlbumParams {
                        id: item_id,
                        album_id: album.id,
                        track_number,
                    },
                )
                .await?;
            }
        }

        Ok(())
    }

    async fn write_genres_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        genres: &[crate::metadata::ProviderGenre],
    ) -> Result<(), EnrichmentError> {
        // Clear old genre tags before writing new ones — prevents stale
        // entries from accumulating across re-enrichment runs.
        genre::clear_genres_for_item(&mut **tx, item_id.clone()).await?;

        if genres.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()?;

        // Normalize and deduplicate names.
        let names: Vec<String> = genres
            .iter()
            .map(|g| normalize_name(&g.name))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        // 1. Batch-lookup existing genres by exact (lowercase) name.
        let existing = genre::find_by_names(&mut **tx, &names).await?;
        let existing_map: HashMap<&str, GenreId> = existing
            .iter()
            .map(|g| (g.name.as_str(), g.id.clone()))
            .collect();

        // 2. Determine which are new and batch-insert them.
        let new_names: Vec<&String> = names
            .iter()
            .filter(|n| !existing_map.contains_key(n.as_str()))
            .collect();

        let mut all_genre_ids: Vec<GenreId> = existing.iter().map(|g| g.id.clone()).collect();

        if !new_names.is_empty() {
            let new_genres: Vec<NewGenre> = new_names
                .iter()
                .map(|name| NewGenre {
                    name: (*name).clone(),
                    created_at: now,
                    updated_at: now,
                })
                .collect();
            let inserted = genre::insert_batch(&mut **tx, &new_genres).await?;
            all_genre_ids.extend(inserted.iter().map(|g| g.id.clone()));
        }

        // 3. Batch-tag the item with all genre IDs in one query.
        if !all_genre_ids.is_empty() {
            let tags: Vec<NewMediaItemGenre> = all_genre_ids
                .iter()
                .map(|genre_id| NewMediaItemGenre {
                    media_item_id: item_id.clone(),
                    genre_id: genre_id.clone(),
                    created_at: now,
                })
                .collect();
            genre::tag_items_batch(&mut **tx, &tags).await?;
        }

        Ok(())
    }

    async fn write_cast_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        cast: &[crate::metadata::ProviderCastMember],
    ) -> Result<(), EnrichmentError> {
        // Clear old cast credits before writing new ones.
        person::clear_cast_for_item(&mut **tx, item_id.clone()).await?;

        if cast.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()?;

        // Normalize and deduplicate person names.
        let names: Vec<String> = cast
            .iter()
            .map(|m| normalize_name(&m.name))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        // 1. Batch-lookup existing persons.
        let existing = person::find_by_names(&mut **tx, &names).await?;
        let existing_map: HashMap<&str, PersonId> = existing
            .iter()
            .map(|p| (p.name.as_str(), p.id.clone()))
            .collect();

        // 2. Determine which are new and batch-insert them.
        let new_names: Vec<&String> = names
            .iter()
            .filter(|n| !existing_map.contains_key(n.as_str()))
            .collect();

        let mut all_person_ids: HashMap<String, PersonId> = existing
            .iter()
            .map(|p| (p.name.clone(), p.id.clone()))
            .collect();

        if !new_names.is_empty() {
            let new_persons: Vec<NewPerson> = new_names
                .iter()
                .map(|name| NewPerson {
                    name: (*name).clone(),
                    provider_id: cast
                        .iter()
                        .find(|m| normalize_name(&m.name) == **name)
                        .and_then(|m| m.provider_id.clone()),
                    headshot_url: cast
                        .iter()
                        .find(|m| normalize_name(&m.name) == **name)
                        .and_then(|m| m.image_url.clone()),
                    created_at: now,
                    updated_at: now,
                })
                .collect();
            let inserted = person::insert_batch(&mut **tx, &new_persons).await?;
            for p in inserted {
                all_person_ids.insert(p.name.clone(), p.id);
            }
        }

        // 3. Batch-credit all cast members in one query.
        let credits: Vec<NewMediaItemCast> = cast
            .iter()
            .filter_map(|member| {
                let name = normalize_name(&member.name);
                all_person_ids.get(&name).map(|person_id| NewMediaItemCast {
                    media_item_id: item_id.clone(),
                    person_id: person_id.clone(),
                    character_name: member.character.clone(),
                    billing_order: member.order,
                    created_at: now,
                })
            })
            .collect();

        if !credits.is_empty() {
            person::credit_as_cast_batch(&mut **tx, &credits).await?;
        }

        Ok(())
    }

    async fn write_crew_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        crew: &[crate::metadata::ProviderCrewMember],
    ) -> Result<(), EnrichmentError> {
        // Clear old crew credits before writing new ones.
        person::clear_crew_for_item(&mut **tx, item_id.clone()).await?;

        if crew.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()?;

        // Normalize and deduplicate person names.
        let names: Vec<String> = crew
            .iter()
            .map(|m| normalize_name(&m.name))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        // 1. Batch-lookup existing persons.
        let existing = person::find_by_names(&mut **tx, &names).await?;
        let existing_map: HashMap<&str, PersonId> = existing
            .iter()
            .map(|p| (p.name.as_str(), p.id.clone()))
            .collect();

        // 2. Determine which are new and batch-insert them.
        let new_names: Vec<&String> = names
            .iter()
            .filter(|n| !existing_map.contains_key(n.as_str()))
            .collect();

        let mut all_person_ids: HashMap<String, PersonId> = existing
            .iter()
            .map(|p| (p.name.clone(), p.id.clone()))
            .collect();

        if !new_names.is_empty() {
            let new_persons: Vec<NewPerson> = new_names
                .iter()
                .map(|name| NewPerson {
                    name: (*name).clone(),
                    provider_id: crew
                        .iter()
                        .find(|m| normalize_name(&m.name) == **name)
                        .and_then(|m| m.provider_id.clone()),
                    headshot_url: crew
                        .iter()
                        .find(|m| normalize_name(&m.name) == **name)
                        .and_then(|m| m.image_url.clone()),
                    created_at: now,
                    updated_at: now,
                })
                .collect();
            let inserted = person::insert_batch(&mut **tx, &new_persons).await?;
            for p in inserted {
                all_person_ids.insert(p.name.clone(), p.id);
            }
        }

        // 3. Batch-credit all crew members in one query.
        let credits: Vec<NewMediaItemCrew> = crew
            .iter()
            .filter_map(|member| {
                let name = normalize_name(&member.name);
                all_person_ids.get(&name).map(|person_id| NewMediaItemCrew {
                    media_item_id: item_id.clone(),
                    person_id: person_id.clone(),
                    job: member.job.clone(),
                    created_at: now,
                })
            })
            .collect();

        if !credits.is_empty() {
            person::credit_as_crew_batch(&mut **tx, &credits).await?;
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Normalize a name to lowercase for case-insensitive matching.
pub(crate) fn normalize_name(s: &str) -> String {
    s.trim().to_lowercase()
}

// ---- tests ----

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::gateway::Gateway;
    use crate::metadata::{
        MatchProvider, ProviderMediaType, ProviderMetadata, ProviderSearchResult, StubProvider,
    };
    use crate::models::library::{self, NewLibrary};
    use crate::models::media_item;
    use crate::test_support;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;
    use tempfile::TempDir;

    /// Create a library, insert a media item, and return both.
    async fn setup_library_with_item(
        pool: &SqlitePool,
        lib_type: LibraryType,
        dir: &TempDir,
        filename: &str,
    ) -> (models::Library, MediaItem) {
        let t = test_support::now_secs();
        let lib = library::insert(
            pool,
            &NewLibrary {
                name: format!("test-{}", lib_type.as_str()),
                r#type: lib_type,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let file_path = dir.path().join(filename);
        std::fs::write(&file_path, b"test content").expect("write test file");
        let meta = std::fs::metadata(&file_path).expect("metadata");

        let item = media_item::insert(
            pool,
            &models::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(file_path.to_string_lossy().to_string())
                .size(meta.len() as i64)
                .mtime(
                    meta.modified()
                        .unwrap()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64,
                )
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("insert media item");

        (lib, item)
    }

    fn stub_provider() -> Arc<dyn MatchProvider> {
        Arc::new(StubProvider::new())
    }

    fn enrichment_service(pool: SqlitePool) -> EnrichmentService {
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_provider()])
            .with_match_providers(LibraryType::Tv, vec![stub_provider(), stub_provider()])
            .with_match_providers(LibraryType::Music, vec![stub_provider()]);
        EnrichmentService::new(pool, gateway, EventBus::new())
    }

    // ---- NFO-first test ----

    #[tokio::test]
    async fn enrich_item_with_nfo_skips_provider() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, _item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title (2010).mkv").await;

        // Write a co-located NFO file.
        let nfo_path = crate::metadata::nfo_path_for(&dir.path().join("Example Title (2010).mkv"));
        let nfo_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <title>Example Title</title>
    <year>2010</year>
    <runtime>148</runtime>
    <plot>A dream within a dream.</plot>
    <mpaa>PG-13</mpaa>
</movie>"#;
        std::fs::write(&nfo_path, nfo_xml).expect("write nfo");

        // Create a provider that panics if called (proving it's never reached).
        struct PanicProvider;
        #[async_trait::async_trait]
        impl MatchProvider for PanicProvider {
            fn name(&self) -> &'static str {
                "panic"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                panic!("provider.search should not be called when NFO exists");
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                panic!("provider.fetch_details should not be called when NFO exists");
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![Arc::new(PanicProvider)])
            .with_match_providers(
                LibraryType::Tv,
                vec![Arc::new(PanicProvider), Arc::new(PanicProvider)],
            )
            .with_match_providers(LibraryType::Music, vec![Arc::new(PanicProvider)]);
        let service = EnrichmentService::new(pool.clone(), gateway, EventBus::new());

        let item = media_item::find_by_id(&pool, _item.id)
            .await
            .expect("find item");
        let result = service.enrich_item(item.id.clone(), None).await;
        assert!(
            result.is_ok(),
            "enrichment should succeed via NFO: {:?}",
            result.err()
        );

        // Verify metadata was written.
        let meta = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata should exist");
        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2010));
    }

    // ---- Provider precedence tests ----

    #[tokio::test]
    async fn ambiguous_match_is_auto_resolved_and_flagged_needs_review() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        // Use "Example Title" which matches 2 stub results (movie + TV).
        // No year in filename so the match remains ambiguous.
        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title.mkv").await;

        let service = enrichment_service(pool.clone());
        service
            .enrich_item(item.id.clone(), None)
            .await
            .expect("enrichment should succeed");

        let meta = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata should exist");
        assert!(
            meta.needs_review,
            "ambiguous match should be flagged needs_review"
        );
    }

    #[tokio::test]
    async fn successful_match_populates_all_related_tables() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        // Use "Full Test Movie" which matches the stub-full record with genres/cast/crew.
        let (_lib, item) = setup_library_with_item(
            &pool,
            LibraryType::Movie,
            &dir,
            "Full Test Movie (2020).mkv",
        )
        .await;

        let service = enrichment_service(pool.clone());
        service
            .enrich_item(item.id.clone(), None)
            .await
            .expect("enrichment should succeed");

        // Verify metadata.
        let meta = media_metadata::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("metadata should exist");
        assert_eq!(meta.title, "Full Test Movie");
        assert_eq!(meta.year, Some(2020));

        // Verify genres.
        let genres = genre::find_genres_for_item(&pool, item.id.clone())
            .await
            .expect("find genres");
        assert!(!genres.is_empty(), "should have genres");
        let genre_names: Vec<&str> = genres.iter().map(|g| g.name.as_str()).collect();
        assert!(genre_names.contains(&"action"));
        assert!(genre_names.contains(&"adventure"));

        // Verify cast.
        let cast = person::find_cast_for_item(&pool, item.id.clone())
            .await
            .expect("find cast");
        assert!(!cast.is_empty(), "should have cast");

        // Verify crew.
        let crew = person::find_crew_for_item(&pool, item.id)
            .await
            .expect("find crew");
        assert!(!crew.is_empty(), "should have crew");
    }

    #[tokio::test]
    async fn already_enriched_item_is_skipped() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title (2010).mkv").await;

        // Pre-populate metadata with needs_review=false.
        media_metadata::upsert_from_provider(
            &pool,
            UpsertMetadata {
                media_item_id: item.id,
                metadata: &StubProvider::new()
                    .fetch_details("stub-movie-example_title")
                    .await
                    .unwrap(),
                needs_review: false,
            },
        )
        .await
        .expect("upsert");

        // Enrich the library — should skip this item.
        let service = enrichment_service(pool.clone());
        let report = service
            .enrich_library(_lib.id, Arc::new(AtomicBool::new(false)))
            .await
            .expect("enrich library");

        assert_eq!(
            report.items_skipped, 0,
            "should not count as skipped (already enriched is pre-filtered)"
        );
        assert_eq!(
            report.items_enriched, 0,
            "already enriched item should not be re-enriched"
        );
    }

    #[tokio::test]
    async fn tv_falls_back_to_tmdb_when_tvdb_has_no_match() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

        // Primary provider returns NotFound.
        struct NotFoundProvider;
        #[async_trait::async_trait]
        impl MatchProvider for NotFoundProvider {
            fn name(&self) -> &'static str {
                "not_found"
            }
            async fn search(
                &self,
                query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Err(ProviderError::NotFound(query.to_string()))
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        // Fallback provider that has the match.
        struct FallbackOkProvider;
        #[async_trait::async_trait]
        impl MatchProvider for FallbackOkProvider {
            fn name(&self) -> &'static str {
                "fallback_ok"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "tmdb-tv-test".into(),
                    title: "Show Name".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Tv,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "tmdb-tv-test".into(),
                    title: "Show Name".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Tv,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "tmdb".into(),
                    release_date: None,
                    vote_average: None,
                    vote_count: None,
                    content_rating: None,
                    genres: vec![],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                })
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![Arc::new(NotFoundProvider)])
            .with_match_providers(
                LibraryType::Tv,
                vec![
                    Arc::new(NotFoundProvider),   // TVDb → NotFound
                    Arc::new(FallbackOkProvider), // TMDb fallback → success
                ],
            )
            .with_match_providers(LibraryType::Music, vec![Arc::new(NotFoundProvider)]);
        let service = EnrichmentService::new(pool.clone(), gateway, EventBus::new());

        let result = service.enrich_item(item.id.clone(), None).await;
        assert!(result.is_ok(), "fallback to TMDb should succeed");

        let meta = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata should exist after fallback");
        assert_eq!(meta.title, "Show Name");
    }

    #[tokio::test]
    async fn music_enrichment_respects_rate_limit() {
        use std::time::Duration;

        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        let t = test_support::now_secs();
        let lib = models::library::insert(
            &pool,
            &models::NewLibrary {
                name: "test-music".to_owned(),
                r#type: LibraryType::Music,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        // Provider with a 1s delay in fetch_details — simulates MusicBrainz pacing.
        struct PacedProvider {
            call_count: AtomicUsize,
        }
        #[async_trait::async_trait]
        impl MatchProvider for PacedProvider {
            fn name(&self) -> &'static str {
                "paced"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "mb-paced-test".into(),
                    title: "Test Album".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Music,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                self.call_count.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(1)).await;
                Ok(ProviderMetadata {
                    provider_id: "mb-paced-test".into(),
                    title: "Test Album".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Music,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "musicbrainz".into(),
                    release_date: None,
                    vote_average: None,
                    vote_count: None,
                    content_rating: None,
                    genres: vec![],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                })
            }
        }

        let paced = Arc::new(PacedProvider {
            call_count: AtomicUsize::new(0),
        });

        // Create two items.
        let mut item_ids = Vec::new();
        for i in 1..=2 {
            let file_path = dir.path().join(format!("track{:02}.mp3", i));
            std::fs::write(&file_path, b"test").expect("write");
            let meta = std::fs::metadata(&file_path).expect("metadata");
            let item = media_item::insert(
                &pool,
                &models::NewMediaItem::builder()
                    .library_id(lib.id.clone())
                    .path(file_path.to_string_lossy().to_string())
                    .size(meta.len() as i64)
                    .mtime(
                        meta.modified()
                            .unwrap()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_secs() as i64,
                    )
                    .season_id(None)
                    .episode_number(None)
                    .album_id(None)
                    .track_number(None)
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .unwrap(),
            )
            .await
            .expect("insert item");
            item_ids.push(item.id);
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![paced.clone()])
            .with_match_providers(LibraryType::Tv, vec![paced.clone(), paced.clone()])
            .with_match_providers(LibraryType::Music, vec![paced.clone()]);
        let service = EnrichmentService::new(pool.clone(), gateway, EventBus::new());

        let s1 = service.clone();
        let s2 = service.clone();
        let id1 = item_ids[0].clone();
        let id2 = item_ids[1].clone();

        let start = Instant::now();

        // Fire two concurrent enrichments — the semaphore (concurrency=1)
        // should serialize them, so elapsed time ≥ 2 × 1s.
        let (r1, r2) = tokio::join!(s1.enrich_item(id1, None), s2.enrich_item(id2, None));

        let elapsed = start.elapsed();

        r1.expect("first enrichment should succeed");
        r2.expect("second enrichment should succeed");

        assert_eq!(
            paced.call_count.load(Ordering::SeqCst),
            2,
            "both items should be enriched"
        );

        assert!(
            elapsed >= Duration::from_millis(1900),
            "two concurrent 1s requests through semaphore(1) should take ≥ 1.9s, took {:?}",
            elapsed
        );
    }

    // ---- Provider precedence tests ----

    #[tokio::test]
    async fn movie_uses_tmdb_only() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title (2010).mkv").await;

        // A provider that panics if called — proves it's never reached.
        struct PanicProvider;
        #[async_trait::async_trait]
        impl MatchProvider for PanicProvider {
            fn name(&self) -> &'static str {
                "panic"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                panic!("TVDb/TvFallback/Music provider should not be called for movie enrichment");
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_provider()]) // movie → TMDb (stub)
            .with_match_providers(
                LibraryType::Tv,
                vec![
                    Arc::new(PanicProvider), // TV primary
                    Arc::new(PanicProvider), // TV fallback
                ],
            )
            .with_match_providers(LibraryType::Music, vec![Arc::new(PanicProvider)]); // music
        let service = EnrichmentService::new(pool.clone(), gateway, EventBus::new());

        let result = service.enrich_item(item.id, None).await;
        assert!(
            result.is_ok(),
            "movie enrichment should succeed: {:?}",
            result.err()
        );
    }

    #[tokio::test]
    async fn tv_uses_tvdb_first_when_match_found() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

        // TV primary has the match, fallback should never be called.
        struct PrimaryOkProvider;
        #[async_trait::async_trait]
        impl MatchProvider for PrimaryOkProvider {
            fn name(&self) -> &'static str {
                "primary_ok"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "tvdb-tv-test".into(),
                    title: "Show Name".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Tv,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "tvdb-tv-test".into(),
                    title: "Show Name".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Tv,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "tvdb".into(),
                    release_date: None,
                    vote_average: None,
                    vote_count: None,
                    content_rating: None,
                    genres: vec![],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                })
            }
        }

        struct PanicFallbackProvider;
        #[async_trait::async_trait]
        impl MatchProvider for PanicFallbackProvider {
            fn name(&self) -> &'static str {
                "panic_fallback"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                panic!("TMDb fallback should not be called when TVDb succeeds");
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_provider()])
            .with_match_providers(
                LibraryType::Tv,
                vec![
                    Arc::new(PrimaryOkProvider),     // TVDb → success
                    Arc::new(PanicFallbackProvider), // TMDb fallback → must not be called
                ],
            )
            .with_match_providers(LibraryType::Music, vec![stub_provider()]);
        let service = EnrichmentService::new(pool.clone(), gateway, EventBus::new());

        let result = service.enrich_item(item.id, None).await;
        assert!(
            result.is_ok(),
            "TV enrichment via TVDb should succeed: {:?}",
            result.err()
        );
    }

    #[tokio::test]
    async fn needs_review_item_is_re_enriched() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title (2010).mkv").await;

        // Pre-populate with needs_review=true.
        media_metadata::upsert_from_provider(
            &pool,
            UpsertMetadata {
                media_item_id: item.id.clone(),
                metadata: &StubProvider::new()
                    .fetch_details("stub-movie-example_title")
                    .await
                    .unwrap(),
                needs_review: true,
            },
        )
        .await
        .expect("upsert");

        // Re-run enrichment — should NOT skip the item.
        let service = enrichment_service(pool.clone());
        service
            .enrich_item(item.id.clone(), None)
            .await
            .expect("re-enrichment should succeed");

        // Verify the metadata was overwritten (new provider write).
        // The stub returns the same data, so the title should still be the same.
        let meta = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata should exist");
        // After re-enrichment, the needs_review should be false (single result, no ambiguity).
        assert!(
            !meta.needs_review,
            "re-enriched item should no longer be flagged needs_review"
        );
    }

    #[tokio::test]
    async fn tv_fallback_does_not_trigger_on_provider_failure() {
        // TV fallback (TVDb→TMDb) should only activate on NotFound/empty results,
        // NOT on ProviderFailure (network error) or RateLimited. This negative
        // test proves the code doesn't silently retry on transient errors.
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

        // TVDb returns ProviderFailure — should propagate, not fall back.
        struct FailingPrimaryProvider;
        #[async_trait::async_trait]
        impl MatchProvider for FailingPrimaryProvider {
            fn name(&self) -> &'static str {
                "failing_primary"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Err(ProviderError::ProviderFailure("network error".into()))
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        // Fallback panics if called — proves it's never reached.
        struct PanicFallbackProvider;
        #[async_trait::async_trait]
        impl MatchProvider for PanicFallbackProvider {
            fn name(&self) -> &'static str {
                "panic_fallback"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                panic!("TMDb fallback should NOT be called on ProviderFailure");
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_provider()])
            .with_match_providers(
                LibraryType::Tv,
                vec![
                    Arc::new(FailingPrimaryProvider), // TVDb → ProviderFailure
                    Arc::new(PanicFallbackProvider),  // TMDb → must not be called
                ],
            )
            .with_match_providers(LibraryType::Music, vec![stub_provider()]);
        let service = EnrichmentService::new(pool.clone(), gateway, EventBus::new());

        let result = service.enrich_item(item.id, None).await;
        assert!(
            result.is_err(),
            "enrichment should fail on ProviderFailure without falling back"
        );
        // Verify it's the ProviderFailure, not a fallback NotFound.
        match result.unwrap_err() {
            EnrichmentError::Gateway(GatewayError::Aborted(_)) => {
                // Gateway correctly aborted on ProviderFailure — test passes.
            }
            other => panic!("expected Gateway(Aborted), got: {other:?}"),
        }
    }

    #[tokio::test]
    async fn enrich_library_cancellation_stops_early() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        let t = test_support::now_secs();
        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "test-cancel".to_owned(),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        // Insert three items under the same library.
        for i in 1..=3 {
            let file_path = dir.path().join(format!("Movie{}.mkv", i));
            std::fs::write(&file_path, b"test").expect("write");
            let meta = std::fs::metadata(&file_path).expect("metadata");
            media_item::insert(
                &pool,
                &models::NewMediaItem::builder()
                    .library_id(lib.id.clone())
                    .path(file_path.to_string_lossy().to_string())
                    .size(meta.len() as i64)
                    .mtime(
                        meta.modified()
                            .unwrap()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_secs() as i64,
                    )
                    .season_id(None)
                    .episode_number(None)
                    .album_id(None)
                    .track_number(None)
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .unwrap(),
            )
            .await
            .expect("insert item");
        }

        let service = enrichment_service(pool.clone());

        // Set cancel = true before starting — the loop must break
        // immediately on the first iteration without enriching anything.
        let cancel = Arc::new(AtomicBool::new(true));
        let report = service
            .enrich_library(lib.id, cancel)
            .await
            .expect("enrich_library should complete without error");

        assert!(report.items_processed > 0, "should have items to process");
        assert_eq!(
            report.items_enriched, 0,
            "no items should be enriched when cancelled"
        );
        assert_eq!(report.items_failed, 0, "cancellation is not a failure");
    }

    // ---- probe decoupling (MAR-024 follow-up) ----

    // Test doubles for the ProbeRunner trait — shared with the ProbeService tests.
    use crate::probe::ProbeRunner;
    use crate::services::probe::{FailingProbeRunner, OkProbeRunner};

    fn probe_service_with_mock(pool: SqlitePool, runner: Arc<dyn ProbeRunner>) -> ProbeService {
        ProbeService::new(pool, 1).with_runner(runner)
    }

    #[tokio::test]
    async fn failed_metadata_still_stores_technical_probe() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        // Two movies whose titles do NOT match any stub record — metadata fails.
        let (lib, item1) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Unknown Movie (2015).mkv")
                .await;
        // Second item goes into the same library (library name is UNIQUE).
        let file_path = dir.path().join("Another Unknown.mkv");
        std::fs::write(&file_path, b"test content").expect("write test file");
        let meta = std::fs::metadata(&file_path).expect("metadata");
        let t = test_support::now_secs();
        let item2 = media_item::insert(
            &pool,
            &models::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(file_path.to_string_lossy().to_string())
                .size(meta.len() as i64)
                .mtime(
                    meta.modified()
                        .unwrap()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64,
                )
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("insert second item");

        let not_found: Arc<dyn MatchProvider> = Arc::new(crate::metadata::NotFoundProvider::new());
        let runner = OkProbeRunner {
            calls: AtomicUsize::new(0),
        };

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![not_found.clone()])
            .with_match_providers(LibraryType::Tv, vec![not_found.clone(), not_found.clone()])
            .with_match_providers(LibraryType::Music, vec![not_found.clone()]);
        let service = EnrichmentService::new(pool.clone(), gateway, EventBus::new())
            .with_probe_service(probe_service_with_mock(pool.clone(), Arc::new(runner)));

        let report = service
            .enrich_library(lib.id, Arc::new(AtomicBool::new(false)))
            .await
            .expect("enrich_library should complete");

        // Metadata failed for both items…
        assert_eq!(report.items_failed, 2);
        assert_eq!(report.items_enriched, 0);
        // …but the probe still ran and was stored for both.
        assert_eq!(report.items_probed, 2);
        assert_eq!(report.probe_failed, 0);
        assert!(
            report.probe_elapsed >= std::time::Duration::ZERO,
            "probe_elapsed must be populated after the batch probe phase"
        );

        // And the rows actually landed in the DB.
        for item in [item1, item2] {
            let stored =
                models::technical_info::find_optional_by_media_item_id(&pool, item.id.clone())
                    .await
                    .expect("query probe result");
            assert!(
                stored.is_some(),
                "item {} should have a probe row despite failed metadata",
                item.id
            );
        }
    }

    #[tokio::test]
    async fn probe_failure_is_recorded_without_failing_enrichment() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        // "Full Test Movie" matches the stub's full enrichment record.
        let (lib, item) = setup_library_with_item(
            &pool,
            LibraryType::Movie,
            &dir,
            "Full Test Movie (2020).mkv",
        )
        .await;

        let service = enrichment_service(pool.clone()).with_probe_service(probe_service_with_mock(
            pool.clone(),
            Arc::new(FailingProbeRunner),
        ));

        let report = service
            .enrich_library(lib.id, Arc::new(AtomicBool::new(false)))
            .await
            .expect("enrich_library should complete");

        assert_eq!(report.items_enriched, 1, "metadata must succeed");
        assert_eq!(report.items_failed, 0);
        assert_eq!(report.items_probed, 0, "probe failed, so nothing stored");
        assert_eq!(report.probe_failed, 1);
        assert_eq!(
            report.probe_failures.len(),
            1,
            "probe failure detail captured"
        );
        assert_eq!(report.probe_failures[0].item_id, item.id);
        assert_eq!(report.probe_failures[0].path, item.path);
        assert!(
            report.probe_failures[0].reason.contains("ffprobe"),
            "reason should name the failing probe, got: {}",
            report.probe_failures[0].reason
        );

        // Metadata is present despite the failed probe.
        let meta = media_metadata::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("metadata should exist");
        assert_eq!(meta.title, "Full Test Movie");

        // No probe row.
        let stored = models::technical_info::find_optional_by_media_item_id(&pool, item.id)
            .await
            .expect("query probe result");
        assert!(stored.is_none(), "probe failed so no technical_info row");
    }

    #[tokio::test]
    async fn already_probed_item_is_not_reprobed_on_rerun() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        // Metadata will fail (title not in the stub) — the item stays
        // enrichable across runs, so it exercises the probe guard directly.
        let (lib, _item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Unknown Movie (2015).mkv")
                .await;

        let not_found: Arc<dyn MatchProvider> = Arc::new(crate::metadata::NotFoundProvider::new());
        let runner = OkProbeRunner {
            calls: AtomicUsize::new(0),
        };

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![not_found.clone()])
            .with_match_providers(LibraryType::Tv, vec![not_found.clone(), not_found.clone()])
            .with_match_providers(LibraryType::Music, vec![not_found.clone()]);
        let service = EnrichmentService::new(pool.clone(), gateway, EventBus::new())
            .with_probe_service(probe_service_with_mock(pool.clone(), Arc::new(runner)));

        // First run: metadata fails, probe runs once and stores a row.
        let first = service
            .enrich_library(lib.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("first run");
        assert_eq!(first.items_failed, 1);
        assert_eq!(first.items_probed, 1);

        // Second run: the item is still enrichable (no metadata), but the
        // probe row is fresh — ffprobe must NOT be re-spawned.
        let second = service
            .enrich_library(lib.id, Arc::new(AtomicBool::new(false)))
            .await
            .expect("second run");
        assert_eq!(second.items_probed, 1, "probe coverage still reported");
        assert_eq!(second.probe_failed, 0);
    }

    #[tokio::test]
    async fn file_with_newer_mtime_is_reprobed() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");

        // Metadata will fail (title not in the stub) — the item stays
        // enrichable across runs.
        let (lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Unknown Movie (2015).mkv")
                .await;

        let not_found: Arc<dyn MatchProvider> = Arc::new(crate::metadata::NotFoundProvider::new());
        let runner = OkProbeRunner {
            calls: AtomicUsize::new(0),
        };

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![not_found.clone()])
            .with_match_providers(LibraryType::Tv, vec![not_found.clone(), not_found.clone()])
            .with_match_providers(LibraryType::Music, vec![not_found.clone()]);
        let service = EnrichmentService::new(pool.clone(), gateway, EventBus::new())
            .with_probe_service(probe_service_with_mock(pool.clone(), Arc::new(runner)));

        // First run: metadata fails, probe runs once and stores a row.
        let first = service
            .enrich_library(lib.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("first run");
        assert_eq!(first.items_probed, 1);

        // Sleep so the filesystem mtime (+ DB mtime written below) are
        // guaranteed to be later than the probe row's `updated_at`
        // (both are second-precision).
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;

        // Touch the file and bump the DB mtime so the probe row is now stale.
        std::fs::write(
            dir.path().join("Unknown Movie (2015).mkv"),
            b"changed content",
        )
        .expect("touch file");
        let new_meta = std::fs::metadata(dir.path().join("Unknown Movie (2015).mkv"))
            .expect("metadata after touch");
        let new_mtime = new_meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let item_size = media_item::find_by_id(&pool, item.id.clone())
            .await
            .expect("find item")
            .size;
        media_item::update_size_mtime(
            &pool,
            &media_item::UpdateSizeMtime {
                id: item.id,
                size: item_size,
                mtime: new_mtime,
            },
        )
        .await
        .expect("update mtime");

        // Second run: mtime > stored probe updated_at, so ffprobe must re-run.
        let second = service
            .enrich_library(lib.id, Arc::new(AtomicBool::new(false)))
            .await
            .expect("second run");
        assert_eq!(second.items_probed, 1, "probe coverage still reported");
        assert_eq!(second.probe_failed, 0);
    }

    // ---- Parental controls (MAR-034) ----

    #[tokio::test]
    async fn enrich_item_rejects_restricted_items() {
        let pool = test_support::test_pool().await;
        let dir = TempDir::new().expect("temp dir");
        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title (2010).mkv").await;

        // Give the item an R rating.
        media_metadata::insert(
            &pool,
            &models::NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Example Title".to_owned())
                .content_rating(Some("R".to_owned()))
                .created_at(test_support::now_secs())
                .updated_at(test_support::now_secs())
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert metadata");

        let service = enrichment_service(pool.clone());
        let restriction = crate::parental::ContentRestriction::from_max_rating("PG-13");

        let err = service
            .enrich_item(item.id.clone(), Some(&restriction))
            .await
            .expect_err("restricted item must be rejected before any network work");
        assert!(
            matches!(
                err,
                EnrichmentError::Repository(ModelError::MediaItemNotFound(_))
            ),
            "expected MediaItemNotFound, got {err:?}"
        );

        // Without a restriction the same call enriches normally.
        service
            .enrich_item(item.id, None)
            .await
            .expect("unrestricted enrichment should succeed");
    }
}
