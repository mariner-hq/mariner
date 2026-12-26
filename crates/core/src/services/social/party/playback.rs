//! Party playback-status recording.
//!
//! The party owns the authoritative playback clock and the connected-seat set;
//! `PlaybackService` owns every persistence rule. This module only snapshots
//! the party state into viewer contexts. Writes serialize per seat, never
//! under the room lock, and never adopt another writer's revision.

use super::*;
use crate::services::PlaybackSessionOptions;
use crate::services::playback::PartyCheckpoint;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(super) struct SeatHistory {
    sequence: AtomicU64,
    cursor: Mutex<Cursor>,
}

#[derive(Default)]
struct Cursor {
    processed: u64,
    revision: Option<i64>,
    fenced: bool,
}

/// A delayed disconnect must never release a replacement seat.
pub struct PartyConnection(pub(super) Arc<SeatHistory>);

/// One participant's playback context captured from the party clock.
pub(super) struct PlaybackSnapshot {
    membership: std::sync::Weak<()>,
    history: Arc<SeatHistory>,
    sequence: u64,
    pub(super) user_id: UserId,
    pub(super) is_admin: bool,
    pub(super) restriction: Option<ContentRestriction>,
    pub(super) item_id: ItemId,
    pub(super) position_seconds: f64,
    pub(super) duration_seconds: f64,
}

impl PlaybackSnapshot {
    fn from_seat(party: &Party, seat: &Seat, now: Instant) -> Option<Self> {
        if party.state != PartyState::Live {
            return None;
        }
        let session = party.session.as_ref()?;
        Some(Self {
            membership: Arc::downgrade(&seat.membership),
            history: Arc::clone(&seat.history),
            sequence: seat.history.sequence.fetch_add(1, Ordering::Relaxed) + 1,
            user_id: seat.user_id.clone(),
            is_admin: seat.is_admin,
            restriction: seat.restriction.clone(),
            item_id: party.item_id.clone(),
            position_seconds: session.position_at(now),
            duration_seconds: party.duration_seconds,
        })
    }

    async fn save(self, playback: &PlaybackService, anchor: bool) {
        let mut cursor = self.history.cursor.lock().await;
        if cursor.fenced || self.sequence <= cursor.processed {
            return;
        }
        if !anchor && (cursor.revision.is_none() || self.duration_seconds <= 0.0) {
            return;
        }
        cursor.processed = self.sequence;
        let checkpoint = PartyCheckpoint {
            user: &self.user_id,
            item: &self.item_id,
            is_admin: self.is_admin,
            restriction: self.restriction.as_ref(),
            expected: cursor.revision,
            membership: &self.membership,
            anchor,
            sample: PlaybackSessionOptions {
                position_seconds: self.position_seconds,
                duration_seconds: self.duration_seconds,
            },
        };
        match playback.party_checkpoint(checkpoint).await {
            Ok(Some(revision)) => cursor.revision = Some(revision),
            Ok(None) => cursor.fenced = true,
            Err(error) => {
                tracing::debug!(user_id=%self.user_id, item_id=%self.item_id, %error, "party playback skipped")
            }
        }
    }
}

impl PartyService {
    /// Snapshot every currently connected seat at `now`; empty unless Live.
    pub(super) fn connected_playback_snapshots(
        party: &Party,
        now: Instant,
    ) -> Vec<PlaybackSnapshot> {
        party
            .seats
            .iter()
            .filter(|seat| seat.connected())
            .filter_map(|seat| PlaybackSnapshot::from_seat(party, seat, now))
            .collect()
    }

    /// Snapshot one seat at `now` (leave/disconnect/connect paths own the seat
    /// lifecycle, so the caller passes the seat explicitly).
    pub(super) fn seat_playback_snapshot(
        party: &Party,
        seat: &Seat,
        now: Instant,
    ) -> Option<PlaybackSnapshot> {
        PlaybackSnapshot::from_seat(party, seat, now)
    }

    /// True begin-of-watching: reset each participant's row at its anchor
    /// while preserving completion and play count.
    pub(super) async fn begin_playback(
        playback: &PlaybackService,
        snapshots: Vec<PlaybackSnapshot>,
    ) {
        for snapshot in snapshots {
            snapshot.save(playback, true).await;
        }
    }

    /// Threshold-based progress write for each snapshotted participant.
    pub(super) async fn record_playback(
        playback: &PlaybackService,
        snapshots: Vec<PlaybackSnapshot>,
    ) {
        for snapshot in snapshots {
            snapshot.save(playback, false).await;
        }
    }

    /// Capture connected seats from a room and write their current party-clock
    /// position without holding the room lock across the DB work.
    pub(super) async fn record_connected_progress(
        &self,
        party_id: &PartyId,
        playback: &PlaybackService,
    ) {
        let Ok(room) = self.room(party_id).await else {
            return;
        };
        let snapshots = {
            let party = room.lock().await;
            Self::connected_playback_snapshots(&party, Instant::now())
        };
        Self::record_playback(playback, snapshots).await;
    }
}
