//! Duplicate review service — detection plus durable resolution.
//!
//! One business capability: surfacing probable duplicate files and recording
//! the admin's resolution so a reviewed group never returns. Detection itself
//! lives in the repository; removal reuses the item-teardown path (DB rows +
//! server caches only — the file on disk is never touched).

use crate::services::{ItemService, ServiceError};
use crate::ItemId;
use mariner_db::models::duplicate_resolution::{self, DuplicateAction, DuplicateResolution};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item::{self, DuplicateGroup, DuplicateItem};
use mariner_db::write_actor::WriteActorHandle;
use mariner_db::DuplicateResolutionId;
use sqlx::SqlitePool;
use std::collections::HashSet;

/// Upper bound on the resolved-history page (and the membership lookup): a
/// duplicate group never realistically exceeds this, and it keeps the admin
/// page and the membership validation bounded.
const RESOLVED_PAGE_LIMIT: i64 = 100;
const MEMBERSHIP_SCAN_GROUPS: i64 = 1_000;
const MEMBERSHIP_SCAN_ITEMS: i64 = 1_000;

/// A cohesive resolution request — the server validates `item_ids` against the
/// group named by `group_key` before anything is deleted.
#[derive(Debug, Clone)]
pub struct ResolveDuplicates {
    pub group_key: String,
    pub action: DuplicateAction,
    pub item_ids: Vec<ItemId>,
    /// Acting admin's username (display-only), when known.
    pub resolved_by: Option<String>,
}

/// Duplicate detection + resolution.
#[derive(Clone)]
pub struct DuplicateService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    item_service: Option<ItemService>,
}

impl DuplicateService {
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

    /// Attach the item service — required to collect cache paths before a
    /// removal (the DB teardown itself runs through the write actor).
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
    /// Groups the admin has already resolved are excluded by the repository.
    pub async fn list_unresolved(
        &self,
        max_groups: i64,
        max_items_per_group: i64,
    ) -> Result<Vec<(DuplicateGroup, Vec<DuplicateItem>)>, ServiceError> {
        Ok(media_item::find_duplicate_groups(&self.pool, max_groups, max_items_per_group).await?)
    }

    /// The newest resolutions, newest first — the admin's bounded undo list.
    pub async fn list_resolved(&self) -> Result<Vec<DuplicateResolution>, ServiceError> {
        Ok(duplicate_resolution::find_all_limited(&self.pool, RESOLVED_PAGE_LIMIT).await?)
    }

    /// Record a resolution. `remove` deletes the selected members first (DB
    /// rows + caches only), in the same savepoint as the resolution write, so
    /// the two can never diverge.
    ///
    /// The server validates `item_ids` against the group named by `group_key`:
    /// an unknown group or a non-member id is rejected before any deletion.
    pub async fn resolve(
        &self,
        request: &ResolveDuplicates,
    ) -> Result<DuplicateResolution, ServiceError> {
        let member_ids = self.group_member_ids(&request.group_key).await?;

        let to_delete: Vec<ItemId> = match request.action {
            DuplicateAction::Acknowledge => Vec::new(),
            DuplicateAction::Remove => {
                if request.item_ids.is_empty() {
                    return Err(
                        ModelError::InvalidModel("remove requires at least one member").into(),
                    );
                }
                for item_id in &request.item_ids {
                    if !member_ids.contains(item_id) {
                        return Err(ModelError::InvalidModel(
                            "item is not a member of this duplicate group",
                        )
                        .into());
                    }
                }
                request.item_ids.clone()
            }
        };

        // Collect cache paths before the rows disappear (downloads are read
        // here). An empty batch is a pure resolution write.
        let cache_paths = match &self.item_service {
            Some(item_service) => item_service.collect_cache_paths(&to_delete).await?,
            None => Vec::new(),
        };

        let id = DuplicateResolutionId::new();
        let resolved_at = mariner_db::util::now_secs()?;
        self.wa()?
            .resolve_duplicates(
                id.to_string(),
                request.group_key.clone(),
                request.action.as_str().to_owned(),
                to_delete,
                request.resolved_by.clone(),
                resolved_at,
            )
            .await
            .map_err(|e| ServiceError::Repository(ModelError::DatabaseError(e.to_string())))?;

        if let Some(item_service) = &self.item_service {
            item_service.cleanup_caches(cache_paths);
        }

        Ok(DuplicateResolution {
            id,
            group_key: request.group_key.clone(),
            action: request.action.as_str().to_owned(),
            resolved_by: request.resolved_by.clone(),
            resolved_at,
        })
    }

    /// Revert a resolution so the group returns to the queue. Idempotent.
    pub async fn undo(&self, group_key: &str) -> Result<(), ServiceError> {
        duplicate_resolution::delete_by_group_key(self.wa()?, group_key).await?;
        Ok(())
    }

    /// The member ids of the unresolved group named by `group_key`, or an error
    /// when no such group exists. Used to authorize a removal server-side.
    async fn group_member_ids(&self, group_key: &str) -> Result<HashSet<ItemId>, ServiceError> {
        let groups = self
            .list_unresolved(MEMBERSHIP_SCAN_GROUPS, MEMBERSHIP_SCAN_ITEMS)
            .await?;
        let group = groups
            .into_iter()
            .find(|(group, _)| group.group_key == group_key)
            .ok_or(ModelError::InvalidModel("unknown duplicate group"))?;
        Ok(group.1.into_iter().map(|item| item.id).collect())
    }
}
