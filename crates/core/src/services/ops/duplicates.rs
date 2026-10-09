//! Duplicate review service — detection plus durable resolution (duplicate review /
//! the duplicate-review policy).
//!
//! One business capability: surfacing probable duplicate files and recording
//! the admin's resolution so a reviewed group never returns. Detection itself
//! lives in the repository; removal reuses [`ItemService::delete`] (DB rows +
//! server caches only — the file on disk is never touched).

use crate::services::{ItemService, ServiceError};
use crate::ItemId;
use mariner_db::models::duplicate_resolution::{self, DuplicateResolution};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item::{self, DuplicateGroup, DuplicateItem};
use mariner_db::write_actor::WriteActorHandle;
use mariner_db::DuplicateResolutionId;
use sqlx::SqlitePool;

/// The two allowed resolution actions.
const ACTION_ACKNOWLEDGE: &str = "acknowledge";
const ACTION_REMOVE: &str = "remove";

/// Duplicate detection + resolution.
#[derive(Clone)]
pub struct DuplicateService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    item_service: Option<ItemService>,
}

impl DuplicateService {
    /// Create a duplicate service backed by the given pool. Writes (resolution
    /// rows) and removal require the optional handles to be attached.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            item_service: None,
        }
    }

    /// Attach the single-writer actor — required to record resolutions.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Attach the item service — required to remove duplicate members.
    pub fn with_item_service(mut self, service: ItemService) -> Self {
        self.item_service = Some(service);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Unresolved duplicate groups, identity-first then size+duration.
    /// A group the admin has already resolved is excluded.
    pub async fn list_unresolved(
        &self,
        max_groups: i64,
        max_items_per_group: i64,
    ) -> Result<Vec<(DuplicateGroup, Vec<DuplicateItem>)>, ServiceError> {
        let resolved = duplicate_resolution::find_all(&self.pool).await?;
        let exclude: Vec<String> = resolved.into_iter().map(|row| row.group_key).collect();
        Ok(
            media_item::find_duplicate_groups(
                &self.pool,
                max_groups,
                max_items_per_group,
                &exclude,
            )
            .await?,
        )
    }

    /// Every resolution, newest first — the admin's undo list.
    pub async fn list_resolved(&self) -> Result<Vec<DuplicateResolution>, ServiceError> {
        Ok(duplicate_resolution::find_all(&self.pool).await?)
    }

    /// Record a resolution. `remove` deletes the given members first (DB rows
    /// only), then persists the resolution; `acknowledge` keeps everything.
    pub async fn resolve(
        &self,
        group_key: &str,
        action: &str,
        item_ids: &[ItemId],
        resolved_by: Option<String>,
    ) -> Result<DuplicateResolution, ServiceError> {
        if action != ACTION_ACKNOWLEDGE && action != ACTION_REMOVE {
            return Err(ModelError::InvalidModel("invalid duplicate resolution action").into());
        }

        if action == ACTION_REMOVE && !item_ids.is_empty() {
            let item_service = self
                .item_service
                .as_ref()
                .ok_or(ServiceError::WriteActorNotConfigured)?;
            for item_id in item_ids {
                item_service.delete(item_id.clone()).await?;
            }
        }

        let resolution = DuplicateResolution {
            id: DuplicateResolutionId::new(),
            group_key: group_key.to_owned(),
            action: action.to_owned(),
            resolved_by,
            resolved_at: mariner_db::util::now_secs()?,
        };
        duplicate_resolution::upsert(self.wa()?, &resolution).await?;
        Ok(resolution)
    }

    /// Revert a resolution so the group returns to the queue. Idempotent.
    pub async fn undo(&self, group_key: &str) -> Result<(), ServiceError> {
        duplicate_resolution::delete_by_group_key(self.wa()?, group_key).await?;
        Ok(())
    }
}
