//! Viewer-scoped reconciliation. The revision is the only ordering signal.
use super::{
    ContentRestriction, ItemId, ModelError, PlaybackService, PlaybackState, ServiceError, UserId,
};
use mariner_db::models::playback_state::{
    self, PlaybackChange, PlaybackMutation, PlaybackSnapshot,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackIntent {
    Progress,
    Replay,
    Reset,
}

pub struct SyncRequest {
    pub base_revision: Option<i64>,
    pub mutation_id: String,
    pub intent: PlaybackIntent,
    pub position_seconds: Option<f64>,
    pub duration_seconds: Option<f64>,
}

impl SyncRequest {
    /// Canonical UUID and exact input bits, before clamping or probe substitution.
    fn receipt(&self, id: uuid::Uuid) -> Result<String, ModelError> {
        const LIMIT: f64 = 31_536_000.0;
        if self.base_revision.is_some_and(|base| base < 0) {
            return Err(ModelError::InvalidModel("negative playback revision"));
        }
        let kind = match self.intent {
            PlaybackIntent::Progress => "progress",
            PlaybackIntent::Replay => "replay",
            PlaybackIntent::Reset => "reset",
        };
        let base = self
            .base_revision
            .map_or_else(|| "-".into(), |v| v.to_string());
        match (self.intent, self.position_seconds, self.duration_seconds) {
            (PlaybackIntent::Reset, None, None) => Ok(format!("{id}:{base}:{kind}")),
            (PlaybackIntent::Progress | PlaybackIntent::Replay, Some(p), Some(d))
                if (0.0..=LIMIT).contains(&p) && d > 0.0 && d <= LIMIT =>
            {
                Ok(format!(
                    "{id}:{base}:{kind}:{}:{}",
                    p.to_bits(),
                    d.to_bits()
                ))
            }
            _ => Err(ModelError::InvalidModel("invalid playback sync seconds")),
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
        let id = uuid::Uuid::parse_str(&request.mutation_id)
            .map_err(|_| ModelError::InvalidModel("invalid mutation_id UUID"))?;
        let receipt = request.receipt(id)?;
        if let Some(last) = &before.receipt
            && last.starts_with(&id.to_string())
        {
            let outcome = if last == &receipt {
                SyncOutcome::Duplicate
            } else {
                SyncOutcome::Conflict
            };
            return Ok(PlaybackSync::from_snapshot(before, outcome));
        }
        let completed = before.state.as_ref().is_some_and(|s| s.completed);
        let allowed = match request.intent {
            PlaybackIntent::Progress => !completed,
            PlaybackIntent::Replay => completed,
            PlaybackIntent::Reset => request.base_revision.is_some(),
        };
        if !allowed || request.base_revision.unwrap_or(0) != before.revision {
            return Ok(PlaybackSync::from_snapshot(before, SyncOutcome::Conflict));
        }
        let change = match (request.position_seconds, request.duration_seconds) {
            (Some(p), Some(d)) => {
                let Some(params) = self.position_update(&user, &item, p, d).await? else {
                    return Ok(PlaybackSync::from_snapshot(before, SyncOutcome::BelowFloor));
                };
                PlaybackChange::Save {
                    params,
                    replay: request.intent == PlaybackIntent::Replay,
                }
            }
            _ => PlaybackChange::Reset(user.clone(), item.clone()),
        };
        let mutation = PlaybackMutation {
            expected_revision: before.revision,
            // Retain the identity to distinguish a concurrent retry from another writer.
            receipt: receipt.clone(),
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
