//! Offline writes require an exact revision. Online starts additionally
//! order the first eligible checkpoint independently of network arrival.
use super::{
    ContentRestriction, ItemId, ModelError, PlaybackService, PlaybackState, ServiceError, UserId,
};
use crate::PlaybackMutationId;
use mariner_db::models::library;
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

#[derive(Debug, Clone)]
pub struct ProgressSample {
    position: f64,
    duration: f64,
    launch: Option<crate::PlaybackLaunchId>,
}

impl ProgressSample {
    pub const LIMIT: f64 = 31_536_000.0;

    pub fn new(position: f64, duration: f64) -> Result<Self, ModelError> {
        if !(0.0..=Self::LIMIT).contains(&position) || !(duration > 0.0 && duration <= Self::LIMIT)
        {
            return Err(ModelError::InvalidModel("invalid playback sync seconds"));
        }
        Ok(Self {
            position,
            duration,
            launch: None,
        })
    }

    pub fn with_launch(mut self, launch: Option<crate::PlaybackLaunchId>) -> Self {
        self.launch = launch;
        self
    }
}

pub enum SyncRequest {
    Progress(PlaybackMutationId, Option<PlaybackRevision>, ProgressSample),
    Replay(PlaybackMutationId, PlaybackRevision, ProgressSample),
    Watched(PlaybackMutationId, PlaybackRevision),
    Reset(PlaybackMutationId, PlaybackRevision),
}

impl SyncRequest {
    /// Canonical UUID and exact input bits, before clamping or probe substitution.
    fn receipt(&self) -> (&PlaybackMutationId, String) {
        let (id, base, kind, sample) = match self {
            Self::Watched(id, base) => return (id, format!("{id}:{}:watched", base.0)),
            Self::Reset(id, base) => return (id, format!("{id}:{}:reset", base.0)),
            Self::Progress(id, base, sample) => (id, *base, "progress", sample),
            Self::Replay(id, base, sample) => (id, Some(*base), "replay", sample),
        };
        let base = base.map_or_else(|| "-".into(), |v| v.0.to_string());
        (
            id,
            format!(
                "{id}:{base}:{kind}:{}:{}{}",
                sample.position.to_bits(),
                sample.duration.to_bits(),
                sample
                    .launch
                    .as_ref()
                    .map(|id| format!(":{id}"))
                    .unwrap_or_default()
            ),
        )
    }

    fn matches(&self, snapshot: &PlaybackSnapshot) -> bool {
        let completed = snapshot.state.as_ref().is_some_and(|s| s.completed);
        match self {
            Self::Progress(_, base, sample) => {
                let expected = base.map_or(0, |v| v.0);
                !completed
                    && (expected == snapshot.revision
                        || (sample.launch.is_some() && expected < snapshot.revision))
            }
            Self::Replay(_, base, _) => completed && base.0 == snapshot.revision,
            Self::Watched(_, base) | Self::Reset(_, base) => base.0 == snapshot.revision,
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
    async fn watched_eligible(&self, media: &super::MediaItem) -> Result<bool, ServiceError> {
        if media.missing_since.is_some() {
            return Ok(false);
        }
        let kind = library::find_by_id(&self.pool, media.library_id.clone())
            .await?
            .r#type;
        Ok(matches!(
            kind,
            library::LibraryType::Movie | library::LibraryType::Tv
        ))
    }

    /// Only for an item already authorized for this viewer by the catalog.
    /// Standalone files in TV libraries share the episode policy.
    pub async fn watched_detail(
        &self,
        user: &UserId,
        media: &super::MediaItem,
    ) -> Result<Option<PlaybackSync>, ServiceError> {
        if !self.watched_eligible(media).await? {
            return Ok(None);
        }
        let current = playback_state::snapshot(&self.pool, user, &media.id).await?;
        Ok(Some(PlaybackSync::from_snapshot(
            current,
            SyncOutcome::Current,
        )))
    }

    pub async fn launch(
        &self,
        user: &UserId,
        item: &ItemId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<(crate::PlaybackLaunchId, PlaybackSync), ServiceError> {
        if self
            .item_for_user(user, is_admin, item, restriction)
            .await?
            .missing_since
            .is_some()
        {
            return Err(ModelError::MediaItemNotFound(item.to_string()).into());
        }
        self.register_launch(user, item).await
    }

    pub(super) async fn register_launch(
        &self,
        user: &UserId,
        item: &ItemId,
    ) -> Result<(crate::PlaybackLaunchId, PlaybackSync), ServiceError> {
        let pair = self.launches.pair(user, item).await;
        let mut order = pair.lock().await;
        let before = playback_state::snapshot(&self.pool, user, item).await?;
        let launch = crate::PlaybackLaunchId::new();
        order.start(launch.clone(), before.revision);
        Ok((
            launch,
            PlaybackSync::from_snapshot(before, SyncOutcome::Current),
        ))
    }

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
        let pair = self.launches.pair(&user, &item).await;
        let mut order = pair.lock().await;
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
        let replay = matches!(request, SyncRequest::Replay(..));
        let expected_revision = match &request {
            SyncRequest::Progress(_, base, _) => base.map_or(0, |v| v.0),
            _ => before.revision,
        };
        let mut launch = None;
        let change = match request {
            SyncRequest::Progress(_, _, sample) | SyncRequest::Replay(_, _, sample) => {
                let Some(params) = self
                    .position_update(&user, &media, sample.position, sample.duration)
                    .await?
                else {
                    return Ok(PlaybackSync::from_snapshot(before, SyncOutcome::BelowFloor));
                };
                launch = sample.launch;
                if launch
                    .as_ref()
                    .is_some_and(|id| !order.accepts(id, expected_revision, before.revision))
                {
                    return Ok(PlaybackSync::from_snapshot(before, SyncOutcome::Conflict));
                }
                PlaybackChange::Save { params, replay }
            }
            SyncRequest::Watched(..) => {
                if !self.watched_eligible(&media).await? {
                    return Err(
                        ModelError::InvalidModel("expected a movie or TV library item").into(),
                    );
                }
                // Manual completion uses server-known seconds only. A 0/0
                // snapshot can be watched without inventing time credit.
                let duration = self
                    .current_duration(&media)
                    .await?
                    .or_else(|| {
                        before
                            .state
                            .as_ref()
                            .map(|state| state.duration_seconds)
                            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                    })
                    .unwrap_or_default();
                PlaybackChange::Save {
                    params: super::UpsertPlaybackState {
                        user_id: user.clone(),
                        media_item_id: item.clone(),
                        position_seconds: duration,
                        duration_seconds: duration,
                        completion: super::CompletionUpdate::Set(true),
                        updated_at: crate::util::now_secs()?,
                    },
                    replay: false,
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
        if applied && let Some(id) = launch {
            order.commit(&id, before.revision + 1);
        }
        drop(order);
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
