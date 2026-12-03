//! Admin playback-session diagnostics — what each live session is doing, and why.
//!
//! Read-only: every field is copied from the HLS session registry or the remux
//! in-flight map. Direct play and HTTP transcode `/stream` requests have no
//! server-side session, so they are out of scope and `coverage` says as much.

use crate::services::{HlsService, HlsSessionScope, RemuxService, ServiceError};
use crate::{ItemId, LibraryId, PartyId, SeasonId, ShowId, UserId};
use mariner_db::models::{library, media_item, media_metadata, tv_season, tv_show, user};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// The response cap; most recent activity wins when it bites, and
/// `total`/`truncated` report the full covered count.
pub const MAX_LISTED_SESSIONS: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionKind {
    Hls,
    Remux,
}

impl SessionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionKind::Hls => "hls",
            SessionKind::Remux => "remux",
        }
    }
}

/// The serving plan — the same vocabulary as the playback availability decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionServePlan {
    /// Served as-is; no server-side session exists, so never reported.
    Direct,
    /// A `-c copy` job producing a cached fMP4.
    Remux,
    Hls,
    /// Request-scoped, so never reported as a session.
    Transcode,
}

impl SessionServePlan {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionServePlan::Direct => "direct",
            SessionServePlan::Remux => "remux",
            SessionServePlan::Hls => "hls",
            SessionServePlan::Transcode => "transcode",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionServeReason {
    PlayerRequestedAdaptiveHls,
    PartyRoomAdaptiveHls,
    /// Codecs play but the container does not, so the source is stream-copied.
    ContainerNotDirectlyPlayable,
}

impl SessionServeReason {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionServeReason::PlayerRequestedAdaptiveHls => "player_requested_adaptive_hls",
            SessionServeReason::PartyRoomAdaptiveHls => "party_room_adaptive_hls",
            SessionServeReason::ContainerNotDirectlyPlayable => "container_not_directly_playable",
        }
    }
}

/// A guest is reported as a guest only: the share token is a bearer credential
/// and never leaves the HLS service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionScope {
    User {
        user_id: String,
        username: Option<String>,
        display_name: Option<String>,
    },
    Party {
        party_id: PartyId,
    },
    Guest,
    /// Remux jobs keep no requester, so the scope is unknown rather than guessed.
    Untracked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPermits {
    /// Holds the kind's concurrency slot; a paused or suspended HLS producer
    /// releases both its global and per-user permits.
    pub concurrency_slot: bool,
    /// HLS only: 0 for remux, which streams a growing file instead of serving segments.
    pub segment_readers: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionSource {
    pub size_bytes: u64,
    pub mtime_unix_secs: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionDiagnostic {
    /// The stable row key: the HLS session UUID, or `remux:<item>:<anchor>`.
    pub session_id: String,
    pub kind: SessionKind,
    pub item_id: ItemId,
    pub item_title: Option<String>,
    pub show_title: Option<String>,
    pub library_id: Option<LibraryId>,
    pub library_name: Option<String>,
    pub scope: SessionScope,
    pub plan: SessionServePlan,
    pub reason: SessionServeReason,
    /// HLS only — remux jobs do not expose their ffmpeg pid.
    pub pid: Option<u32>,
    pub paused: bool,
    /// `None` for remux, which does not track readers.
    pub reader_count: Option<usize>,
    pub permits: SessionPermits,
    /// `None` for remux.
    pub segments_served: Option<u64>,
    pub source: Option<SessionSource>,
    pub start_seconds: f64,
    /// Empty for remux.
    pub tiers: Vec<String>,
    /// `None` when unknown (remux).
    pub audio_passthrough: Option<bool>,
    /// `None` when unknown (remux).
    pub output_codec: Option<String>,
    pub started_at_unix: i64,
    pub last_activity_at_unix: i64,
}

/// What the view covers, and deliberately does not — reported so the surface
/// never implies more than it knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionCoverage {
    pub direct_play_sessions: bool,
    pub http_transcode_sessions: bool,
    pub offline_downloads: bool,
}

impl SessionCoverage {
    /// The covered set: HLS sessions and in-flight remux jobs only.
    pub const fn covered() -> Self {
        Self {
            direct_play_sessions: false,
            http_transcode_sessions: false,
            offline_downloads: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActiveSessions {
    pub generated_at_unix: i64,
    /// The covered session count before the cap.
    pub total: usize,
    pub limit: usize,
    pub truncated: bool,
    /// Always present so a client can say what it sees.
    pub coverage: SessionCoverage,
    /// The sessions, most recent activity first.
    pub sessions: Vec<SessionDiagnostic>,
}

#[derive(Clone)]
pub struct SessionDiagnosticsService {
    pool: SqlitePool,
    hls: HlsService,
    remux: RemuxService,
}

impl SessionDiagnosticsService {
    pub fn new(pool: SqlitePool, hls: HlsService, remux: RemuxService) -> Self {
        Self { pool, hls, remux }
    }

    /// Completed HLS entries (lingering to serve the tail) and exited remux jobs
    /// are excluded. Enrichment is batched — one query per catalogue dimension,
    /// never one per session.
    pub async fn active_sessions(&self) -> Result<ActiveSessions, ServiceError> {
        let now = unix_now();
        let mut rows = self.collect_rows().await;
        self.enrich(&mut rows).await?;

        rows.sort_by(|a, b| {
            b.last_activity_at
                .cmp(&a.last_activity_at)
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        let total = rows.len();
        rows.truncate(MAX_LISTED_SESSIONS);

        Ok(ActiveSessions {
            generated_at_unix: now,
            total,
            limit: MAX_LISTED_SESSIONS,
            truncated: total > MAX_LISTED_SESSIONS,
            coverage: SessionCoverage::covered(),
            sessions: rows
                .into_iter()
                .map(|row| row.into_diagnostic(now))
                .collect(),
        })
    }

    /// Copy both registries into rows with relative instants; no DB reads yet.
    async fn collect_rows(&self) -> Vec<SessionRow> {
        let mut rows = Vec::new();

        for snapshot in self.hls.session_snapshots().await {
            if snapshot.completed {
                continue;
            }
            let (scope, reason) = match snapshot.scope {
                HlsSessionScope::User { user_id } => (
                    SessionScope::User {
                        user_id,
                        username: None,
                        display_name: None,
                    },
                    SessionServeReason::PlayerRequestedAdaptiveHls,
                ),
                HlsSessionScope::Party { party_id } => (
                    SessionScope::Party { party_id },
                    SessionServeReason::PartyRoomAdaptiveHls,
                ),
                HlsSessionScope::Guest => (
                    SessionScope::Guest,
                    SessionServeReason::PlayerRequestedAdaptiveHls,
                ),
            };
            rows.push(SessionRow {
                session_id: snapshot.session_id,
                kind: SessionKind::Hls,
                item_id: snapshot.item_id,
                scope,
                plan: SessionServePlan::Hls,
                reason,
                pid: snapshot.transcode_pid,
                paused: snapshot.paused,
                reader_count: Some(snapshot.reader_count),
                permits: SessionPermits {
                    concurrency_slot: snapshot.holds_transcode_slot,
                    segment_readers: snapshot.segment_readers_in_flight,
                },
                segments_served: Some(snapshot.segments_served),
                source: snapshot.source.map(|source| SessionSource {
                    size_bytes: source.size_bytes,
                    mtime_unix_secs: source.modified_unix_secs,
                }),
                start_seconds: snapshot.start_seconds,
                tiers: snapshot.tier_names,
                audio_passthrough: snapshot.audio_passthrough,
                output_codec: snapshot.output_codec.map(str::to_owned),
                started_at: snapshot.started_at,
                last_activity_at: snapshot.last_activity_at,
                item_title: None,
                show_title: None,
                library_id: None,
                library_name: None,
            });
        }

        for job in self.remux.in_flight_snapshots().await {
            // An exited job is finished work, not active playback (the map drops
            // it in the same step).
            if job.exited {
                continue;
            }
            rows.push(SessionRow {
                // Remux jobs are keyed by cache identity, not a minted UUID.
                session_id: format!("remux:{}:{:.3}", job.item_id, job.start_seconds),
                kind: SessionKind::Remux,
                item_id: job.item_id,
                scope: SessionScope::Untracked,
                plan: SessionServePlan::Remux,
                reason: SessionServeReason::ContainerNotDirectlyPlayable,
                pid: None,
                paused: false,
                reader_count: None,
                permits: SessionPermits {
                    concurrency_slot: true,
                    segment_readers: 0,
                },
                segments_served: None,
                source: Some(SessionSource {
                    size_bytes: job.source_size,
                    mtime_unix_secs: job.source_mtime_unix_secs,
                }),
                start_seconds: job.start_seconds,
                tiers: Vec::new(),
                audio_passthrough: None,
                output_codec: None,
                started_at: job.started_at,
                // A remux job has no finer activity signal than its start.
                last_activity_at: job.started_at,
                item_title: None,
                show_title: None,
                library_id: None,
                library_name: None,
            });
        }

        rows
    }

    async fn enrich(&self, rows: &mut [SessionRow]) -> Result<(), ServiceError> {
        if rows.is_empty() {
            return Ok(());
        }

        let item_ids = unique_sorted(rows.iter().map(|row| row.item_id.clone()));
        let items = media_item::find_by_ids(&self.pool, &item_ids).await?;
        let items: HashMap<ItemId, media_item::MediaItem> = items
            .into_iter()
            .map(|item| (item.id.clone(), item))
            .collect();

        let season_ids = unique_sorted(items.values().filter_map(|item| item.season_id.clone()));
        let seasons = tv_season::find_by_ids(&self.pool, &season_ids).await?;
        let season_show: HashMap<SeasonId, ShowId> = seasons
            .into_iter()
            .map(|season| (season.id, season.show_id))
            .collect();
        let show_ids = unique_sorted(season_show.values().cloned());
        let shows = tv_show::find_by_ids(&self.pool, &show_ids).await?;
        let show_titles: HashMap<ShowId, String> = shows
            .into_iter()
            .map(|show| (show.id, show.title))
            .collect();

        let metadata = media_metadata::find_by_media_item_ids(&self.pool, &item_ids).await?;
        let titles: HashMap<ItemId, String> = metadata
            .into_iter()
            .map(|meta| (meta.media_item_id, meta.title))
            .collect();

        let libraries = library::find_all(&self.pool).await?;
        let library_names: HashMap<LibraryId, String> = libraries
            .into_iter()
            .map(|lib| (lib.id, lib.name))
            .collect();

        // Only real accounts are looked up; a non-UUID owner key keeps its
        // username unresolved.
        let user_ids = unique_sorted(rows.iter().filter_map(|row| match &row.scope {
            SessionScope::User { user_id, .. } => UserId::parse_str(user_id).ok(),
            _ => None,
        }));
        let identities = user::find_identities_by_ids(&self.pool, &user_ids).await?;
        let users: HashMap<UserId, user::UserIdentity> = identities
            .into_iter()
            .map(|identity| (identity.id.clone(), identity))
            .collect();

        for row in rows.iter_mut() {
            let item = items.get(&row.item_id);
            row.library_id = item.map(|item| item.library_id.clone());
            row.library_name = row
                .library_id
                .as_ref()
                .and_then(|id| library_names.get(id))
                .cloned();
            row.item_title = titles.get(&row.item_id).cloned();
            row.show_title = item
                .and_then(|item| item.season_id.as_ref())
                .and_then(|season_id| season_show.get(season_id))
                .and_then(|show_id| show_titles.get(show_id))
                .cloned();
            if let SessionScope::User {
                user_id,
                username,
                display_name,
            } = &mut row.scope
                && let Some(identity) = UserId::parse_str(user_id)
                    .ok()
                    .and_then(|id| users.get(&id))
            {
                *username = Some(identity.username.clone());
                *display_name = identity.display_name.clone();
            }
        }

        Ok(())
    }
}

/// Convert a monotonic instant to absolute Unix seconds, relative to `now`.
fn absolute_unix(now: i64, instant: Instant) -> i64 {
    now.saturating_sub(instant.elapsed().as_secs().min(i64::MAX as u64) as i64)
}

/// Current Unix time in seconds (0 on the impossible pre-epoch clock).
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

fn unique_sorted<T: Ord + Clone + std::hash::Hash>(ids: impl Iterator<Item = T>) -> Vec<T> {
    let set: HashSet<T> = ids.collect();
    let mut ids: Vec<T> = set.into_iter().collect();
    ids.sort();
    ids
}

/// Intermediate row with relative instants; converted to [`SessionDiagnostic`] at the end.
struct SessionRow {
    session_id: String,
    kind: SessionKind,
    item_id: ItemId,
    scope: SessionScope,
    plan: SessionServePlan,
    reason: SessionServeReason,
    pid: Option<u32>,
    paused: bool,
    reader_count: Option<usize>,
    permits: SessionPermits,
    segments_served: Option<u64>,
    source: Option<SessionSource>,
    start_seconds: f64,
    tiers: Vec<String>,
    audio_passthrough: Option<bool>,
    output_codec: Option<String>,
    started_at: Instant,
    last_activity_at: Instant,
    item_title: Option<String>,
    show_title: Option<String>,
    library_id: Option<LibraryId>,
    library_name: Option<String>,
}

impl SessionRow {
    fn into_diagnostic(self, now: i64) -> SessionDiagnostic {
        SessionDiagnostic {
            session_id: self.session_id,
            kind: self.kind,
            item_id: self.item_id,
            item_title: self.item_title,
            show_title: self.show_title,
            library_id: self.library_id,
            library_name: self.library_name,
            scope: self.scope,
            plan: self.plan,
            reason: self.reason,
            pid: self.pid,
            paused: self.paused,
            reader_count: self.reader_count,
            permits: self.permits,
            segments_served: self.segments_served,
            source: self.source,
            start_seconds: self.start_seconds,
            tiers: self.tiers,
            audio_passthrough: self.audio_passthrough,
            output_codec: self.output_codec,
            started_at_unix: absolute_unix(now, self.started_at),
            last_activity_at_unix: absolute_unix(now, self.last_activity_at),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{HlsSessionScope, HlsSourceIdentity, HlsTestSessionSeed};
    use crate::test_support::{
        SeedMediaItemOptions, TestDb, seed_tv_season, seed_tv_show, seed_user,
    };
    use crate::test_support::{seed_library, seed_media_item, seed_media_metadata, test_db};

    /// A service over freshly migrated state; the caller registers sessions first.
    fn registries() -> (HlsService, RemuxService) {
        (
            HlsService::new(std::path::PathBuf::from("./data/hls-test"), 3600, 8, 8),
            RemuxService::new(std::path::PathBuf::from("./data/remux-test"), 2, 604_800),
        )
    }

    fn hls_seed(session_id: &str, item_id: ItemId, library_id: LibraryId) -> HlsTestSessionSeed {
        HlsTestSessionSeed {
            session_id: session_id.to_owned(),
            item_id,
            library_id,
            scope: HlsSessionScope::Guest,
            completed: false,
            producer_live: true,
            paused: false,
            transcode_pid: None,
            reader_count: 0,
            segments_served: 0,
            source: None,
            start_seconds: 0.0,
        }
    }

    async fn seed_movie(db: &TestDb) -> (crate::Library, crate::MediaItem) {
        let library = seed_library(
            &db.handle,
            "Movies",
            crate::LibraryType::Movie,
            "/media/movies",
        )
        .await;
        let item = seed_media_item(&db.handle, &library.id, "/media/movies/film.mkv").await;
        seed_media_metadata(&db.handle, &item.id, "The Film").await;
        (library, item)
    }

    #[tokio::test]
    async fn hls_session_reports_plan_reason_readers_pid_and_source() {
        let db = test_db().await;
        let (library, item) = seed_movie(&db).await;
        let user = seed_user(&db.handle, "alice", false).await;
        let (hls, remux) = registries();

        let mut seed = hls_seed(
            "11111111-1111-4111-8111-111111111111",
            item.id.clone(),
            library.id.clone(),
        );
        seed.scope = HlsSessionScope::User {
            user_id: user.id.to_string(),
        };
        seed.producer_live = true;
        seed.transcode_pid = Some(4242);
        seed.reader_count = 2;
        seed.segments_served = 7;
        seed.start_seconds = 12.5;
        seed.source = Some(HlsSourceIdentity {
            modified_unix_secs: 1_700_000_000,
            size_bytes: 9_000_000,
        });
        hls.register_test_session_for_diagnostics(seed).await;

        let service = SessionDiagnosticsService::new(db.pool.clone(), hls, remux);
        let listing = service.active_sessions().await.expect("listing");

        assert_eq!(listing.total, 1);
        assert!(!listing.truncated);
        assert_eq!(listing.limit, MAX_LISTED_SESSIONS);
        let session = &listing.sessions[0];
        assert_eq!(session.kind, SessionKind::Hls);
        assert_eq!(session.plan.as_str(), "hls");
        assert_eq!(session.reason.as_str(), "player_requested_adaptive_hls");
        assert_eq!(session.pid, Some(4242));
        assert_eq!(session.reader_count, Some(2));
        assert_eq!(session.segments_served, Some(7));
        assert!(session.permits.concurrency_slot);
        assert_eq!(session.start_seconds, 12.5);
        assert_eq!(
            session.source,
            Some(SessionSource {
                size_bytes: 9_000_000,
                mtime_unix_secs: 1_700_000_000,
            })
        );
        assert_eq!(session.item_title.as_deref(), Some("The Film"));
        assert_eq!(session.library_name.as_deref(), Some("Movies"));
        match &session.scope {
            SessionScope::User {
                user_id,
                username,
                display_name,
            } => {
                assert_eq!(user_id, &user.id.to_string());
                assert_eq!(username.as_deref(), Some("alice"));
                assert_eq!(display_name.as_deref(), Some("alice"));
            }
            other => panic!("expected a user scope, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn completed_hls_session_is_not_listed() {
        let db = test_db().await;
        let (library, item) = seed_movie(&db).await;
        let (hls, remux) = registries();
        let mut seed = hls_seed("22222222-2222-4222-8222-222222222222", item.id, library.id);
        seed.completed = true;
        hls.register_test_session_for_diagnostics(seed).await;

        let service = SessionDiagnosticsService::new(db.pool.clone(), hls, remux);
        let listing = service.active_sessions().await.expect("listing");
        assert_eq!(listing.total, 0);
        assert!(listing.sessions.is_empty());
    }

    #[tokio::test]
    async fn paused_session_reports_the_released_transcode_slot() {
        let db = test_db().await;
        let (library, item) = seed_movie(&db).await;
        let (hls, remux) = registries();
        let mut seed = hls_seed("33333333-3333-4333-8333-333333333333", item.id, library.id);
        seed.paused = true;
        hls.register_test_session_for_diagnostics(seed).await;

        let service = SessionDiagnosticsService::new(db.pool.clone(), hls, remux);
        let listing = service.active_sessions().await.expect("listing");
        let session = &listing.sessions[0];
        assert!(session.paused);
        assert!(
            !session.permits.concurrency_slot,
            "a suspended transcode releases the slot"
        );
    }

    #[tokio::test]
    async fn episode_session_reports_its_show_title() {
        let db = test_db().await;
        let library = seed_library(&db.handle, "TV", crate::LibraryType::Tv, "/media/tv").await;
        let show = seed_tv_show(&db.handle, &library.id, "The Show", None).await;
        let season = seed_tv_season(&db.handle, &show.id, 1).await;
        let item = crate::test_support::seed_media_item_with(
            &db.handle,
            &library.id,
            "/media/tv/show/s01e01.mkv",
            SeedMediaItemOptions {
                season_id: Some(season.id),
                episode_number: Some(1),
                ..SeedMediaItemOptions::default()
            },
        )
        .await;
        seed_media_metadata(&db.handle, &item.id, "Pilot").await;
        let (hls, remux) = registries();
        hls.register_test_session_for_diagnostics(hls_seed(
            "44444444-4444-4444-8444-444444444444",
            item.id,
            library.id,
        ))
        .await;

        let service = SessionDiagnosticsService::new(db.pool.clone(), hls, remux);
        let listing = service.active_sessions().await.expect("listing");
        let session = &listing.sessions[0];
        assert_eq!(session.item_title.as_deref(), Some("Pilot"));
        assert_eq!(session.show_title.as_deref(), Some("The Show"));
    }

    #[tokio::test]
    async fn remux_job_is_listed_with_its_source_revision() {
        let db = test_db().await;
        let (library, item) = seed_movie(&db).await;
        let (hls, remux) = registries();
        remux
            .register_test_in_flight(item.id.clone(), 1_234_567, 1_700_000_100, 42.0)
            .await;

        let service = SessionDiagnosticsService::new(db.pool.clone(), hls, remux);
        let listing = service.active_sessions().await.expect("listing");
        assert_eq!(listing.total, 1);
        let session = &listing.sessions[0];
        assert_eq!(session.kind, SessionKind::Remux);
        assert_eq!(session.plan.as_str(), "remux");
        assert_eq!(session.reason.as_str(), "container_not_directly_playable");
        assert_eq!(session.scope, SessionScope::Untracked);
        assert_eq!(session.pid, None);
        assert_eq!(session.reader_count, None);
        assert_eq!(session.segments_served, None);
        assert_eq!(session.start_seconds, 42.0);
        assert_eq!(
            session.source,
            Some(SessionSource {
                size_bytes: 1_234_567,
                mtime_unix_secs: 1_700_000_100,
            })
        );
        // The library comes from the item catalogue, never from a fabricated id.
        assert_eq!(session.library_id.as_ref(), Some(&library.id));
        assert_eq!(session.library_name.as_deref(), Some("Movies"));
        assert_eq!(session.item_title.as_deref(), Some("The Film"));
    }

    #[tokio::test]
    async fn guest_session_reports_guest_without_a_token() {
        let db = test_db().await;
        let (library, item) = seed_movie(&db).await;
        let (hls, remux) = registries();
        hls.register_test_session_for_diagnostics(hls_seed(
            "55555555-5555-4555-8555-555555555555",
            item.id,
            library.id,
        ))
        .await;

        let service = SessionDiagnosticsService::new(db.pool.clone(), hls, remux);
        let listing = service.active_sessions().await.expect("listing");
        assert_eq!(listing.sessions[0].scope, SessionScope::Guest);
        // The scope enum has no token variant; the debug rendering must not leak one.
        let rendered = format!("{:?}", listing.sessions[0]);
        assert!(!rendered.contains("guest:"));
    }

    #[tokio::test]
    async fn party_session_reports_its_room() {
        let db = test_db().await;
        let (library, item) = seed_movie(&db).await;
        let (hls, remux) = registries();
        let party_id = PartyId::new();
        let mut seed = hls_seed("66666666-6666-4666-8666-666666666666", item.id, library.id);
        seed.scope = HlsSessionScope::Party {
            party_id: party_id.clone(),
        };
        hls.register_test_session_for_diagnostics(seed).await;

        let service = SessionDiagnosticsService::new(db.pool.clone(), hls, remux);
        let listing = service.active_sessions().await.expect("listing");
        let session = &listing.sessions[0];
        assert_eq!(session.reason.as_str(), "party_room_adaptive_hls");
        assert_eq!(session.scope, SessionScope::Party { party_id });
    }

    #[tokio::test]
    async fn list_is_capped_at_the_documented_limit() {
        let db = test_db().await;
        let (library, item) = seed_movie(&db).await;
        let (hls, remux) = registries();
        for index in 0..(MAX_LISTED_SESSIONS + 5) {
            let mut seed = hls_seed(
                &format!("00000000-0000-4000-8000-{index:012}"),
                item.id.clone(),
                library.id.clone(),
            );
            seed.segments_served = index as u64;
            hls.register_test_session_for_diagnostics(seed).await;
        }

        let service = SessionDiagnosticsService::new(db.pool.clone(), hls, remux);
        let listing = service.active_sessions().await.expect("listing");
        assert_eq!(listing.total, MAX_LISTED_SESSIONS + 5);
        assert_eq!(listing.limit, MAX_LISTED_SESSIONS);
        assert!(listing.truncated);
        assert_eq!(listing.sessions.len(), MAX_LISTED_SESSIONS);
    }

    #[tokio::test]
    async fn sessions_sort_most_recent_activity_first() {
        let db = test_db().await;
        let (library, item) = seed_movie(&db).await;
        let (hls, remux) = registries();
        hls.register_test_session_for_diagnostics(hls_seed(
            "77777777-7777-4777-8777-777777777777",
            item.id.clone(),
            library.id.clone(),
        ))
        .await;
        // A remux job registered afterwards has the later activity stamp.
        remux
            .register_test_in_flight(item.id, 10, 1_700_000_000, 0.0)
            .await;

        let service = SessionDiagnosticsService::new(db.pool.clone(), hls, remux);
        let listing = service.active_sessions().await.expect("listing");
        assert_eq!(listing.sessions[0].kind, SessionKind::Remux);
        assert_eq!(listing.sessions[1].kind, SessionKind::Hls);
    }
}
