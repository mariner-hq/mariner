//! Lock discipline: the per-room [`Mutex`] is never held across an await of
//! the session ops or a DB query. State-changing flows lock → validate +
//! snapshot → unlock → await → re-lock → apply/broadcast — the room mutex
//! never crosses an await.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use thiserror::Error;
use tokio::sync::{Mutex, RwLock, broadcast};

use crate::events::{EventAudience, EventBus, EventEnvelope};
use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::error::ServiceError;
use crate::services::hls::{
    HlsService, HlsServiceError, HlsSessionOptions, PlaybackRequest, StartedHlsSession,
    party_permit_key,
};
use crate::services::parental::assert_item_viewable;
use crate::services::{PlaybackService, StreamService};
use crate::{ItemId, LibraryId, PartyId, SubtitleId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item::{self, MediaItem};
use mariner_db::models::{media_metadata, tv_season, tv_show, user};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Maximum participant seats per party.
pub const PARTY_MAX_PARTICIPANTS: usize = 8;
/// Registry bound that guards creation abuse; rooms are tiny, but unbounded
/// growth is still unbounded growth.
pub const PARTY_MAX_ROOMS: usize = 64;
/// Per-user bound on simultaneously-held seats: one user cannot fill the
/// registry alone, while real family usage never approaches it.
pub const PARTY_MAX_ACTIVE_ROOMS_PER_USER: usize = 3;
/// Per-seat bound on concurrent party-SSE connections: each connection fans
/// out every broadcast, so an open-connection loop multiplies work for the room.
pub const PARTY_MAX_CONNECTIONS_PER_SEAT: u32 = 8;
/// Room broadcast buffer, larger than 30 s of heartbeats so a lagging client
/// gets a lag error and reconnects instead of silently losing state.
pub const PARTY_ROOM_CHANNEL_CAPACITY: usize = 256;
/// Heartbeat cadence while a party is playing (the binary spawns the loop).
pub const PARTY_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);
/// Sweep cadence: seat-grace expiry, empty-room teardown, session health.
pub const PARTY_SWEEP_INTERVAL: Duration = Duration::from_secs(15);
/// Periodic party-clock playback-status checkpoint cadence (matches the solo
/// player's ~10s position-save interval).
pub const PARTY_PLAYBACK_CHECKPOINT_INTERVAL: Duration = Duration::from_secs(10);
/// How long a seat with zero live connections is kept before eviction; the
/// grace absorbs wifi blips and laptop-lid closes, since reconnect is the
/// SSE connection itself.
pub const PARTY_SEAT_DISCONNECT_GRACE: Duration = Duration::from_secs(30);
/// Forward margin for the in-window seek rule: a seek past the live position
/// plus this lead re-mints instead of waiting on a not-yet-encoded segment.
pub const PARTY_SEEK_LEAD_SECONDS: f64 = 5.0;
/// Minimum content left after a re-mint anchor. An anchor in the final second
/// produces no segments and stalls every member, so re-mints cap at
/// `duration − PARTY_MINT_END_RUNWAY_S`.
pub const PARTY_MINT_END_RUNWAY_S: f64 = 1.0;
/// How often the sweep re-validates a connected seat's ongoing access, so a
/// revocation cuts room powers within this interval without a DB roundtrip
/// every tick.
pub const PARTY_ENTITLEMENT_RECHECK: Duration = Duration::from_secs(30);
/// Re-mint attempts (session crashed/ended while seats remain) before the
/// party ends with `stream_failed`.
pub const PARTY_MINT_RETRY_CEILING: u32 = 3;

/// Ring depth kept per room for chat backfill: a (re)joining or lagging member
/// sees the last messages through the detail's `recent_chat`; chat is never
/// persisted and dies with the room.
pub const PARTY_CHAT_RING_CAPACITY: usize = 50;
/// Longest chat body in Unicode scalar values, so a ZWJ emoji sequence is
/// never split by the cap.
pub const PARTY_CHAT_MAX_LEN: usize = 500;
/// Minimum gap between one member's text messages, so a flood cannot spam the
/// room channel or every client's render path.
pub const PARTY_CHAT_TEXT_COOLDOWN: Duration = Duration::from_millis(300);
/// Minimum gap between one member's reactions; the client caps bursts
/// visually, and this keeps the channel quiet server-side.
pub const PARTY_CHAT_REACTION_COOLDOWN: Duration = Duration::from_secs(1);
/// Server-authoritative reaction whitelist, mirrored by the web preset strip;
/// the server rejects anything not in this set.
pub const PARTY_CHAT_REACTION_EMOJIS: &[&str] =
    &["❤️", "🔥", "😂", "👍", "😮", "😢", "😍", "🙏", "🎉", "😅"];

// ---------------------------------------------------------------------------
// Domain state
// ---------------------------------------------------------------------------

/// Map an HLS failure: a held slot surfaces as `Busy` (the API's 503 retry);
/// everything else passes through transparently.
fn map_hls_err(e: HlsServiceError) -> PartyError {
    match e {
        HlsServiceError::Busy | HlsServiceError::StorageBudgetExhausted => PartyError::Busy,
        other => PartyError::Hls(other),
    }
}

/// Whether a char is a Unicode bidi override/isolate control — Cf characters
/// `char::is_control` misses that could visually reorder a message inside its
/// `dir="auto"` bubble. Legitimate Cf joiners used by emoji/scripts are kept.
fn is_bidi_override(c: char) -> bool {
    matches!(
        c,
        '\u{202A}'
            | '\u{202B}'
            | '\u{202C}'
            | '\u{202D}'
            | '\u{202E}'
            | '\u{2066}'
            | '\u{2067}'
            | '\u{2068}'
            | '\u{2069}'
    )
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

impl PartySessionOps for HlsService {
    fn start_playback_session<'a>(
        &'a self,
        stream: &'a StreamService,
        playback: &'a PlaybackService,
        events: &'a EventBus,
        request: PlaybackRequest,
        options: HlsSessionOptions,
    ) -> BoxFuture<'a, Result<StartedHlsSession, HlsServiceError>> {
        Box::pin(async move {
            HlsService::start_playback_session(self, stream, playback, events, request, options)
                .await
        })
    }

    fn end_session<'a>(
        &'a self,
        session_id: &'a str,
        user_id: &'a UserId,
        is_admin: bool,
    ) -> BoxFuture<'a, Result<(), HlsServiceError>> {
        Box::pin(async move { HlsService::end_session(self, session_id, user_id, is_admin).await })
    }

    fn session_completed<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Option<bool>> {
        Box::pin(async move { HlsService::session_completed(self, session_id).await })
    }

    fn prune_party_permit<'a>(&'a self, party_id: &'a PartyId) -> BoxFuture<'a, ()> {
        Box::pin(async move { HlsService::prune_party_permit(self, party_id).await })
    }
}

// ---------------------------------------------------------------------------
// Service
// ---------------------------------------------------------------------------

mod actor;
mod error;
mod model;
mod playback;
pub use playback::PartyConnection;
mod registry;
mod service;

pub use actor::*;
pub use error::*;
pub use model::*;
pub use registry::*;
pub use service::*;

#[cfg(test)]
mod tests;
