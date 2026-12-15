//! Party playback-status recording.
//!
//! The party owns the authoritative playback clock and the connected-seat set;
//! `PlaybackService` owns every persistence rule. This module only snapshots
//! the party state into viewer contexts and calls the shared playback-status
//! entry points (`start_session` for a true begin, `update_position` for
//! progress). Every write is best-effort and never runs under the room lock.

use super::*;
use crate::services::PlaybackSessionOptions;

/// One participant's playback context captured from the party clock.
pub(super) struct PlaybackSnapshot {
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
            user_id: seat.user_id.clone(),
            is_admin: seat.is_admin,
            restriction: seat.restriction.clone(),
            item_id: party.item_id.clone(),
            position_seconds: session.position_at(now),
            duration_seconds: party.duration_seconds,
        })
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
            if let Err(error) = playback
                .start_session(
                    snapshot.user_id.clone(),
                    snapshot.item_id.clone(),
                    PlaybackSessionOptions {
                        position_seconds: snapshot.position_seconds,
                        duration_seconds: snapshot.duration_seconds,
                    },
                    snapshot.is_admin,
                    snapshot.restriction.as_ref(),
                )
                .await
            {
                tracing::debug!(
                    user_id = %snapshot.user_id,
                    item_id = %snapshot.item_id,
                    error = %error,
                    "party playback begin skipped"
                );
            }
        }
    }

    /// Threshold-based progress write for each snapshotted participant.
    pub(super) async fn record_playback(
        playback: &PlaybackService,
        snapshots: Vec<PlaybackSnapshot>,
    ) {
        for snapshot in snapshots {
            // `update_position` rejects non-positive durations; an unprobed
            // item's begin-created row simply stays untouched until probed.
            if snapshot.duration_seconds <= 0.0 {
                continue;
            }
            if let Err(error) = playback
                .update_position(
                    snapshot.user_id.clone(),
                    snapshot.item_id.clone(),
                    snapshot.position_seconds,
                    snapshot.duration_seconds,
                    snapshot.is_admin,
                    snapshot.restriction.as_ref(),
                )
                .await
            {
                tracing::debug!(
                    user_id = %snapshot.user_id,
                    item_id = %snapshot.item_id,
                    error = %error,
                    "party playback progress skipped"
                );
            }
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
