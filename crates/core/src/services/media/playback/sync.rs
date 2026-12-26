//! Viewer-scoped reconciliation. The revision is the only ordering signal.
use super::{
    ContentRestriction, ItemId, ModelError, PlaybackService, PlaybackState, ServiceError, UserId,
};
use crate::PlaybackMutationId;
use mariner_db::models::playback_state::{
    self, PlaybackChange, PlaybackMutation, PlaybackSnapshot,
};
use std::collections::HashSet;

pub const BATCH_LIMIT: usize = 50;

pub struct SnapshotBatch(Vec<ItemId>);

impl SnapshotBatch {
    pub fn new(ids: Vec<ItemId>) -> Result<Self, ModelError> {
        if !(1..=BATCH_LIMIT).contains(&ids.len())
            || ids.iter().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(ModelError::InvalidModel(
                "expected 1..50 distinct media item IDs",
            ));
        }
        Ok(Self(ids))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackRevision(i64);

impl PlaybackRevision {
    pub fn new(value: i64) -> Result<Self, ModelError> {
        if value < 0 {
            return Err(ModelError::InvalidModel("negative playback revision"));
        }
        Ok(Self(value))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ProgressSample {
    position: f64,
    duration: f64,
}

impl ProgressSample {
    pub const LIMIT: f64 = 31_536_000.0;

    pub fn new(position: f64, duration: f64) -> Result<Self, ModelError> {
        if !(0.0..=Self::LIMIT).contains(&position) || !(duration > 0.0 && duration <= Self::LIMIT)
        {
            return Err(ModelError::InvalidModel("invalid playback sync seconds"));
        }
        Ok(Self { position, duration })
    }
}

pub enum SyncRequest {
    Progress(PlaybackMutationId, Option<PlaybackRevision>, ProgressSample),
    Replay(PlaybackMutationId, PlaybackRevision, ProgressSample),
    Reset(PlaybackMutationId, PlaybackRevision),
}

impl SyncRequest {
    /// Canonical UUID and exact input bits, before clamping or probe substitution.
    fn receipt(&self) -> (&PlaybackMutationId, String) {
        let (id, base, kind, sample) = match self {
            Self::Reset(id, base) => return (id, format!("{id}:{}:reset", base.0)),
            Self::Progress(id, base, sample) => (id, *base, "progress", sample),
            Self::Replay(id, base, sample) => (id, Some(*base), "replay", sample),
        };
        let base = base.map_or_else(|| "-".into(), |v| v.0.to_string());
        (
            id,
            format!(
                "{id}:{base}:{kind}:{}:{}",
                sample.position.to_bits(),
                sample.duration.to_bits()
            ),
        )
    }

    fn matches(&self, snapshot: &PlaybackSnapshot) -> bool {
        let completed = snapshot.state.as_ref().is_some_and(|s| s.completed);
        match self {
            Self::Progress(_, base, _) => {
                !completed && base.map_or(0, |v| v.0) == snapshot.revision
            }
            Self::Replay(_, base, _) => completed && base.0 == snapshot.revision,
            Self::Reset(_, base) => base.0 == snapshot.revision,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    Current,
    Applied,
    Conflict,
    Duplicate,
    BelowFloor,
}

pub struct PlaybackSync {
    pub revision: i64,
    pub state: Option<PlaybackState>,
    pub outcome: SyncOutcome,
}

impl PlaybackSync {
    fn from_snapshot(snapshot: PlaybackSnapshot, outcome: SyncOutcome) -> Self {
        Self {
            revision: snapshot.revision,
            state: snapshot.state,
            outcome,
        }
    }
}

impl PlaybackService {
    pub async fn snapshots(
        &self,
        user: UserId,
        batch: SnapshotBatch,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Vec<(ItemId, Option<PlaybackSync>)>, ServiceError> {
        let mut visible =
            playback_state::visible_snapshots(&self.pool, &user, &batch.0, is_admin, restriction)
                .await?;
        Ok(batch
            .0
            .into_iter()
            .map(|id| {
                let sync = visible
                    .remove(&id)
                    .map(|s| PlaybackSync::from_snapshot(s, SyncOutcome::Current));
                (id, sync)
            })
            .collect())
    }

    pub async fn reconcile(
        &self,
        user: UserId,
        item: ItemId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
        request: Option<SyncRequest>,
    ) -> Result<PlaybackSync, ServiceError> {
        let media = self
            .item_for_user(&user, is_admin, &item, restriction)
            .await?;
        if media.missing_since.is_some() {
            return Err(ModelError::MediaItemNotFound(item.to_string()).into());
        }
        let before = playback_state::snapshot(&self.pool, &user, &item).await?;
        let Some(request) = request else {
            return Ok(PlaybackSync::from_snapshot(before, SyncOutcome::Current));
        };
        let (id, receipt) = request.receipt();
        if let Some(last) = &before.receipt
            && last.starts_with(id.as_str())
        {
            let outcome = if last == &receipt {
                SyncOutcome::Duplicate
            } else {
                SyncOutcome::Conflict
            };
            return Ok(PlaybackSync::from_snapshot(before, outcome));
        }
        if !request.matches(&before) {
            return Ok(PlaybackSync::from_snapshot(before, SyncOutcome::Conflict));
        }
        let change = match request {
            SyncRequest::Progress(_, _, sample) | SyncRequest::Replay(_, _, sample) => {
                let Some(params) = self
                    .position_update(&user, &item, sample.position, sample.duration)
                    .await?
                else {
                    return Ok(PlaybackSync::from_snapshot(before, SyncOutcome::BelowFloor));
                };
                PlaybackChange::Save {
                    params,
                    replay: matches!(request, SyncRequest::Replay(..)),
                }
            }
            SyncRequest::Reset(..) => PlaybackChange::Reset(user.clone(), item.clone()),
        };
        let mutation = PlaybackMutation {
            expected_revision: before.revision,
            // Retain the identity to distinguish a concurrent retry from another writer.
            receipt: Some(receipt.clone()),
            change,
        };
        let applied = playback_state::compare_and_set(self.wa()?, mutation).await?;
        let after = playback_state::snapshot(&self.pool, &user, &item).await?;
        // A later legacy write may already have superseded our accepted update.
        let outcome = if after.receipt.as_ref() != Some(&receipt) {
            SyncOutcome::Conflict
        } else if applied {
            SyncOutcome::Applied
        } else {
            SyncOutcome::Duplicate
        };
        Ok(PlaybackSync::from_snapshot(after, outcome))
    }
}
