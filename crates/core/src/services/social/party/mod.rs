//! Server-authoritative watch-together parties.
//!
//! A party is an in-memory room: one item, a set of participant seats, and a
//! server-owned playback timeline. The server is the clock — it broadcasts
//! authoritative transport snapshots (play/pause/position) over a per-party
//! broadcast channel, and every client is a view of that state, never a peer.
//!
//! Rooms are deliberately NOT persisted (same posture as the HLS session
//! registry): a server restart drops them. The only collaborators crossing
//! module boundaries are the HLS session machinery (mint/end/completion via
//! [`PartySessionOps`]) and the item/user repositories used by the access
//! checks every join/start performs.
//!
//! The room channel is deliberately NOT the viewer-scoped
//! `EventBus`/SSE fan-out: that channel is filtered by `EventAudience`, but
//! party transport state must reach only current participants (server-side
//! membership, not UI filtering). HlsService reads participant membership
//! through [`PartyRegistry`] so its serving gate can accept any current
//! participant of a party-owned session without a core-service cycle.
//! Presence-only lifecycle events (`party.created` / `party.ended`) DO ride
//! the viewer-scoped `/api/v1/events` stream with an `Authenticated`
//! audience — discovery is for non-members (the nav indicator / item-page
//! join affordance), and the payloads carry party id/state only: never item
//! identity or transport state.
//!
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
use crate::{ItemId, LibraryId, PartyId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item::{self, MediaItem};
use mariner_db::models::{media_metadata, tv_season, tv_show, user};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Maximum participant seats per party.
pub const PARTY_MAX_PARTICIPANTS: usize = 8;
/// Registry bound: guards creation abuse. Rooms are tiny, but unbounded
/// growth is still unbounded growth.
pub const PARTY_MAX_ROOMS: usize = 64;
/// Per-user bound on simultaneously-held seats across rooms (gauntlet M3):
/// one user must not be able to fill the registry alone by opening a room
/// per viewable item and holding each alive with an SSE connection. Rooms
/// are per-item and seats die with their disconnect grace, so a family's
/// real usage (one or two simultaneous watch-parties) never approaches this.
pub const PARTY_MAX_ACTIVE_ROOMS_PER_USER: usize = 3;
/// Per-seat bound on concurrent party-SSE connections (gauntlet M3): a
/// member's room events fan out once per open connection, so an unbounded
/// open-connection loop multiplies every broadcast for everyone in the room.
/// Legitimate multi-tab/multi-device viewing is a handful.
pub const PARTY_MAX_CONNECTIONS_PER_SEAT: u32 = 8;
/// Room broadcast buffer — larger than 30 s of 1 Hz heartbeats, so a client
/// that missed a window gets a lag error (and reconnects fresh) instead of
/// silently losing transport state.
pub const PARTY_ROOM_CHANNEL_CAPACITY: usize = 256;
/// Heartbeat cadence while a party is playing (the binary spawns the loop).
pub const PARTY_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);
/// Sweep cadence: seat-grace expiry, empty-room teardown, session health.
pub const PARTY_SWEEP_INTERVAL: Duration = Duration::from_secs(15);
/// How long a seat with zero live party-SSE connections is kept before the
/// sweep evicts it. The grace absorbs wifi blips / laptop-lid closes
/// (EventSource auto-reconnects — the recovery signal is the SSE connection
/// itself, not a client POST).
pub const PARTY_SEAT_DISCONNECT_GRACE: Duration = Duration::from_secs(30);
/// Forward margin for the in-window seek rule: a seek beyond the live
/// position plus this lead re-mints the shared session instead of making
/// followers wait on a not-yet-encoded segment.
pub const PARTY_SEEK_LEAD_SECONDS: f64 = 5.0;
/// Minimum content a re-mint anchor must leave after it (s), mirroring the
/// web player's solo far-seek cap (`HLS_END_RUNWAY_S`). A session anchored
/// in the very last second of content produces no segments — the encoder
/// hits EOF before the first — and "completes" instantly, leaving every
/// member stuck at loading. Re-mint anchors are therefore capped at
/// `duration − PARTY_MINT_END_RUNWAY_S` so the tail always has runway and
/// plays out to `ended`.
pub const PARTY_MINT_END_RUNWAY_S: f64 = 1.0;
/// How often the sweep re-validates a CONNECTED seat's ongoing access to the
/// party item (library grant + rating, rebuilt from the member's current DB
/// row). Mirrors the HLS serving gate's per-user grant window: revocation
/// cuts a member's room powers within this interval, without a DB roundtrip
/// on every sweep tick.
pub const PARTY_ENTITLEMENT_RECHECK: Duration = Duration::from_secs(30);
/// Re-mint attempts (session crashed/ended while seats remain) before the
/// party ends with `stream_failed`.
pub const PARTY_MINT_RETRY_CEILING: u32 = 3;

/// Ring-buffer depth kept per room for chat backfill: a member who (re)joins
/// or whose SSE lagged sees the room's last messages/reactions through the
/// party detail's `recent_chat`. Bounded; dies with the room (throw-away by
/// design — chat is never persisted).
pub const PARTY_CHAT_RING_CAPACITY: usize = 50;
/// Longest chat body in Unicode scalar values — ZWJ emoji sequences count a
/// few scalars each, so a plain char cap stays generous and never splits an
/// emoji.
pub const PARTY_CHAT_MAX_LEN: usize = 500;
/// Minimum gap between one member's TEXT messages. A flood must not spam the
/// room channel or every client's render path.
pub const PARTY_CHAT_TEXT_COOLDOWN: Duration = Duration::from_millis(300);
/// Minimum gap between one member's REACTIONS — a burst is capped visually
/// client-side anyway; this keeps the channel quiet server-side.
pub const PARTY_CHAT_REACTION_COOLDOWN: Duration = Duration::from_secs(1);
/// The reaction emoji set — the server-authoritative whitelist (a reaction
/// body must be exactly one of these). Mirrored by the web preset strip
/// (`party-constants.ts` `PARTY_REACTION_EMOJIS`); the server rejects
/// anything not in this set.
pub const PARTY_CHAT_REACTION_EMOJIS: &[&str] =
    &["❤️", "🔥", "😂", "👍", "😮", "😢", "😍", "🙏", "🎉", "😅"];

// ---------------------------------------------------------------------------
// Domain state
// ---------------------------------------------------------------------------

/// Map an HLS failure: a held slot surfaces as `Busy` (the API's 503 retry);
/// everything else passes through transparently.
fn map_hls_err(e: HlsServiceError) -> PartyError {
    match e {
        HlsServiceError::Busy => PartyError::Busy,
        other => PartyError::Hls(other),
    }
}

/// Whether a char is a Unicode bidi override/embedding/isolate control — the
/// Cf characters (`char::is_control` misses them) that let a message
/// visually REORDER inside its `dir="auto"` bubble: spoofing a system line,
/// another member's sender label, or hiding text inside benign-looking
/// content (gauntlet L4). Stripped with the Cc controls at send time.
/// Deliberately NOT stripping all Cf — ZWJ/joiner sequences are part of
/// legitimate emoji and script rendering — only the explicit direction
/// overrides (U+202A..E) and isolates (U+2066..9).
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
mod registry;
mod service;

pub use actor::*;
pub use error::*;
pub use model::*;
pub use registry::*;
pub use service::*;

#[cfg(test)]
mod tests;
