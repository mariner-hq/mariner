//! Party playback-status recording.
//!
//! The party owns the authoritative playback clock and the connected-seat set;
//! `PlaybackService` owns every persistence rule. This module only snapshots
//! the party state into viewer contexts. Writes serialize per seat, never
//! under the room lock, and never adopt another writer's revision.

use super::*;
use crate::services::PlaybackSessionOptions;
use crate::services::playback::PartyCheckpoint;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::MutexGuard;

#[derive(Default)]
pub(super) struct SeatHistory {
    sequence: AtomicU64,
    initial: OnceLock<Initial>,
    cursor: Mutex<Cursor>,
}

struct Initial {
    launch: crate::PlaybackLaunchId,
    base: i64,
    anchor: PlaybackSessionOptions,
}

#[cfg(test)]
impl SeatHistory {
    pub(super) async fn hold_writes(&self) -> impl Drop + '_ {
        self.cursor.lock().await
    }
}

#[derive(Default)]
struct Cursor {
    processed: u64,
    pending: Option<(bool, PlaybackSessionOptions)>,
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
        if cursor.fenced {
            return;
        }
        if !anchor && self.duration_seconds <= 0.0 {
            return;
        }
        let Some(initial) = self.history.initial.get() else {
            return; // A seat that never connected owns no playback history.
        };
        // Keep only the newest capture. An older callback can retry a failed
        // write, but can never substitute its own clock for the pending one.
        if self.sequence > cursor.processed {
            cursor.processed = self.sequence;
            cursor.pending = Some((
                anchor,
                PlaybackSessionOptions {
                    position_seconds: self.position_seconds,
                    duration_seconds: self.duration_seconds,
                },
            ));
        }
        let Some((anchor, sample)) = cursor.pending else {
            return;
        };
        // Whichever checkpoint reaches the seat first can finish the initial
        // anchor. Preserve it even for a below-floor tick; after a transient
        // failure the next sample still uses the original pinned revision.
        if cursor.revision.is_none() && !anchor && self.membership.upgrade().is_some() {
            self.write(playback, &mut cursor, initial.base, true, initial.anchor)
                .await;
            if cursor.revision.is_none() {
                return;
            }
        }
        let base = cursor.revision.unwrap_or(initial.base);
        if self
            .write(playback, &mut cursor, base, anchor, sample)
            .await
        {
            cursor.pending = None;
        }
    }

    async fn write(
        &self,
        playback: &PlaybackService,
        cursor: &mut Cursor,
        base: i64,
        anchor: bool,
        sample: PlaybackSessionOptions,
    ) -> bool {
        let Some(initial) = self.history.initial.get() else {
            return false;
        };
        let checkpoint = PartyCheckpoint {
            launch: &initial.launch,
            user: &self.user_id,
            item: &self.item_id,
            is_admin: self.is_admin,
            restriction: self.restriction.as_ref(),
            expected: base,
            membership: &self.membership,
            anchor,
            sample,
        };
        match playback.party_checkpoint(checkpoint).await {
            Ok(Some(revision)) => {
                cursor.revision = Some(revision);
                true
            }
            Ok(None) => {
                cursor.fenced = true;
                false
            }
            Err(error) => {
                tracing::debug!(user_id=%self.user_id, item_id=%self.item_id, %error, "party playback skipped");
                false
            }
        }
    }
}

impl PartyService {
    /// Recheck identities after each unlocked read. A new connection during
    /// the mint must be included, but a replacement seat cannot inherit a base.
    pub(super) async fn prepare_live<'a>(
        room: &'a Mutex<Party>,
        playback: &PlaybackService,
        duration_seconds: f64,
    ) -> Result<MutexGuard<'a, Party>, PartyError> {
        let mut bases: Vec<(Arc<SeatHistory>, (crate::PlaybackLaunchId, i64))> = Vec::new();
        loop {
            let party = room.lock().await;
            if party.state != PartyState::Lobby {
                return Err(PartyError::AlreadyStarted);
            }
            bases.retain(|(history, _)| {
                party
                    .seats
                    .iter()
                    .any(|s| s.connected() && Arc::ptr_eq(history, &s.history))
            });
            let missing = party.seats.iter().find(|s| {
                s.connected()
                    && !bases
                        .iter()
                        .any(|(history, _)| Arc::ptr_eq(history, &s.history))
            });
            let Some(seat) = missing else {
                for (history, (launch, base)) in bases {
                    history.initial.get_or_init(|| Initial {
                        launch,
                        base,
                        anchor: PlaybackSessionOptions {
                            position_seconds: 0.0,
                            duration_seconds,
                        },
                    });
                }
                return Ok(party);
            };
            let history = Arc::clone(&seat.history);
            let user = seat.user_id.clone();
            let item = party.item_id.clone();
            drop(party);
            bases.push((history, playback.party_base(&user, &item).await?));
        }
    }

    /// A lobby connection will be initialized by start. First live joins
    /// pin their own clock and revision; reconnects retain the existing fence.
    pub(super) async fn prepare_connection<'a>(
        room: &'a Mutex<Party>,
        history: &Arc<SeatHistory>,
        user: &UserId,
        playback: &PlaybackService,
    ) -> Result<MutexGuard<'a, Party>, PartyError> {
        let party = room.lock().await;
        if party.state == PartyState::Lobby || history.initial.get().is_some() {
            return Ok(party);
        }
        let item = party.item_id.clone();
        drop(party);
        let (launch, base) = playback.party_base(user, &item).await?;
        let party = room.lock().await;
        let session = party.session.as_ref().ok_or_else(|| {
            PartyError::Internal("live party missing playback session".to_owned())
        })?;
        history.initial.get_or_init(|| Initial {
            launch,
            base,
            anchor: PlaybackSessionOptions {
                position_seconds: session.position_at(Instant::now()),
                duration_seconds: party.duration_seconds,
            },
        });
        Ok(party)
    }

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
