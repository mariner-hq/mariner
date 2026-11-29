//! DTOs for the admin active-playback-session diagnostics surface
//! (`GET /api/v1/admin/sessions`).
//!
//! These are *serving* sessions (HLS transcodes, remux jobs) — not the
//! authentication sessions the `/api/v1/sessions` endpoints manage.

use mariner_core::services::{SessionCoverage, SessionDiagnostic, SessionScope, SessionSource};
use serde::Serialize;
use utoipa::ToSchema;

/// The item a session is serving, with the catalogue names an operator needs
/// to recognise it — never a filesystem path.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActiveSessionItemResponse {
    /// The media item id.
    pub id: String,
    /// The item's title, when metadata exists.
    pub title: Option<String>,
    /// The owning show's title for an episode, when known.
    pub show_title: Option<String>,
    /// The item's library id, when the item still exists.
    pub library_id: Option<String>,
    /// The library's display name, when the library still exists.
    pub library_name: Option<String>,
}

/// Who a session serves.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActiveSessionScopeResponse {
    /// `user`, `party`, `guest`, or `untracked` (the kind records no
    /// requester — remux jobs keep no requester identity). A guest is
    /// reported as a guest only; the share token never appears in a response.
    pub kind: String,
    /// The owning account id, for a `user` scope.
    pub user_id: Option<String>,
    /// The owning account's username, when the account still exists.
    pub username: Option<String>,
    /// The owning account's display name, when set.
    pub display_name: Option<String>,
    /// The party room id, for a `party` scope.
    pub party_id: Option<String>,
}

/// The concurrency permits a session currently holds.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActiveSessionPermitsResponse {
    /// The session holds its kind's concurrency slot: for HLS the global
    /// transcode permit (the per-user permit is acquired and released with
    /// it, and a paused/suspended producer releases both), for remux the
    /// remux concurrency permit.
    pub concurrency_slot: bool,
    /// HLS only: segment-reader permits currently held (0 for remux).
    pub segment_readers: u32,
}

/// The source revision a session was minted against.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActiveSessionSourceResponse {
    /// Source length in bytes.
    pub size_bytes: u64,
    /// Source modification time in Unix seconds.
    pub mtime_unix_secs: i64,
}

/// One active playback session.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActiveSessionResponse {
    /// The stable row key: the HLS session UUID, or
    /// `remux:<item_id>:<anchor_seconds>` for a remux job.
    pub session_id: String,
    /// `hls` or `remux`.
    pub kind: String,
    /// The serving plan: `direct`, `remux`, `hls`, or `transcode`. Only
    /// server-owned sessions appear, so today it is always `hls` or `remux`
    /// (the coverage block documents the rest).
    pub plan: String,
    /// Why the server serves the session this way —
    /// `player_requested_adaptive_hls`, `party_room_adaptive_hls`, or
    /// `container_not_directly_playable`.
    pub reason: String,
    /// The item being served, with catalogue names.
    pub item: ActiveSessionItemResponse,
    /// Who the session serves.
    pub scope: ActiveSessionScopeResponse,
    /// The child process pid, when one is running (HLS only — remux jobs do
    /// not expose their ffmpeg pid).
    pub pid: Option<u32>,
    /// Whether the transcode is suspended by the pause watchdog.
    pub paused: bool,
    /// Attached readers; `null` when the kind does not track readers (remux).
    pub reader_count: Option<usize>,
    /// The permits the session currently holds.
    pub permits: ActiveSessionPermitsResponse,
    /// `.ts` segments served; `null` when not applicable (remux).
    pub segments_served: Option<u64>,
    /// The source revision the session encodes.
    pub source: Option<ActiveSessionSourceResponse>,
    /// The playback anchor the session starts at (seconds).
    pub start_seconds: f64,
    /// The active rendition tier names (empty for remux).
    pub tiers: Vec<String>,
    /// The ladder's audio handling; `null` when unknown (remux).
    pub audio_passthrough: Option<bool>,
    /// The ladder's output video codec; `null` when unknown (remux).
    pub output_codec: Option<String>,
    /// When the session started (Unix seconds).
    pub started_at: i64,
    /// The most recent serving activity (Unix seconds).
    pub last_activity_at: i64,
}

impl ActiveSessionResponse {
    /// Build the response row from the service diagnostic.
    pub fn from_diagnostic(session: &SessionDiagnostic) -> Self {
        let (kind, user_id, username, display_name, party_id) = match &session.scope {
            SessionScope::User {
                user_id,
                username,
                display_name,
            } => (
                "user",
                Some(user_id.clone()),
                username.clone(),
                display_name.clone(),
                None,
            ),
            SessionScope::Party { party_id } => {
                ("party", None, None, None, Some(party_id.to_string()))
            }
            SessionScope::Guest => ("guest", None, None, None, None),
            SessionScope::Untracked => ("untracked", None, None, None, None),
        };
        Self {
            session_id: session.session_id.clone(),
            kind: session.kind.as_str().to_owned(),
            plan: session.plan.as_str().to_owned(),
            reason: session.reason.as_str().to_owned(),
            item: ActiveSessionItemResponse {
                id: session.item_id.to_string(),
                title: session.item_title.clone(),
                show_title: session.show_title.clone(),
                library_id: session.library_id.as_ref().map(ToString::to_string),
                library_name: session.library_name.clone(),
            },
            scope: ActiveSessionScopeResponse {
                kind: kind.to_owned(),
                user_id,
                username,
                display_name,
                party_id,
            },
            pid: session.pid,
            paused: session.paused,
            reader_count: session.reader_count,
            permits: ActiveSessionPermitsResponse {
                concurrency_slot: session.permits.concurrency_slot,
                segment_readers: session.permits.segment_readers,
            },
            segments_served: session.segments_served,
            source: session
                .source
                .as_ref()
                .map(ActiveSessionSourceResponse::from_source),
            start_seconds: session.start_seconds,
            tiers: session.tiers.clone(),
            audio_passthrough: session.audio_passthrough,
            output_codec: session.output_codec.clone(),
            started_at: session.started_at_unix,
            last_activity_at: session.last_activity_at_unix,
        }
    }
}

impl ActiveSessionSourceResponse {
    fn from_source(source: &SessionSource) -> Self {
        Self {
            size_bytes: source.size_bytes,
            mtime_unix_secs: source.mtime_unix_secs,
        }
    }
}

/// Which session kinds this view covers, and which it deliberately does not.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActiveSessionsCoverageResponse {
    /// Direct-play requests are stateless; no session exists to inspect.
    pub direct_play_sessions: bool,
    /// HTTP transcode streams are request-scoped; none is tracked.
    pub http_transcode_sessions: bool,
    /// Offline downloads are persisted rows with their own admin surface
    /// (`GET /api/v1/admin/downloads`), not playback sessions.
    pub offline_downloads: bool,
}

impl ActiveSessionsCoverageResponse {
    fn from_coverage(coverage: SessionCoverage) -> Self {
        Self {
            direct_play_sessions: coverage.direct_play_sessions,
            http_transcode_sessions: coverage.http_transcode_sessions,
            offline_downloads: coverage.offline_downloads,
        }
    }
}

/// The bounded active-session list.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActiveSessionsResponse {
    /// When the list was produced (Unix seconds).
    pub generated_at: i64,
    /// The full number of covered sessions before the cap.
    pub total: usize,
    /// The cap applied to `sessions` (currently 50).
    pub limit: usize,
    /// Whether the cap dropped any session.
    pub truncated: bool,
    /// The covered set — always present so a client can say what it sees.
    pub coverage: ActiveSessionsCoverageResponse,
    /// The sessions, most recent activity first.
    pub sessions: Vec<ActiveSessionResponse>,
}

impl ActiveSessionsResponse {
    /// Build the response from the service listing.
    pub fn from_listing(listing: &mariner_core::services::ActiveSessions) -> Self {
        Self {
            generated_at: listing.generated_at_unix,
            total: listing.total,
            limit: listing.limit,
            truncated: listing.truncated,
            coverage: ActiveSessionsCoverageResponse::from_coverage(listing.coverage),
            sessions: listing
                .sessions
                .iter()
                .map(ActiveSessionResponse::from_diagnostic)
                .collect(),
        }
    }
}
