//! Override service — manual metadata overrides for a single media item.
//!
//! One business capability: reading, applying, and clearing the manual
//! per-field overrides that layer on top of provider metadata. Field-name and
//! value-shape validation lives in the repository (`apply_override` /
//! `clear_override`); this service adds the item-existence check so a bad id
//! is a 404 rather than a database error.

use crate::parental::ContentRestriction;
use crate::services::parental::assert_item_viewable;
use crate::services::ServiceError;
use crate::ItemId;
use mariner_db::models::media_item;
use mariner_db::models::media_metadata::MediaMetadata;
use mariner_db::models::metadata_override::{self, ApplyOverride, MetadataOverride};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// The full override view of one item: the raw provider row plus every manual
/// override row, ready for DTO mapping.
#[derive(Debug, Clone)]
pub struct OverrideDetail {
    /// The raw provider metadata row (`None` when the item has not been
    /// enriched yet).
    pub provider: Option<MediaMetadata>,
    /// Every manual override row for the item.
    pub overrides: Vec<MetadataOverride>,
}

/// Override capability: manual metadata editing on top of provider values.
#[derive(Clone)]
pub struct OverrideService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl OverrideService {
    /// Create an override service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// The pool — exposed for the library-grant gate in the API layer.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Attach the single-writer handle. Must be called before any write.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// The write-actor handle, panicking if it was never attached.
    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Read the provider row and all override rows for an item.
    ///
    /// Returns `ModelError::MediaItemNotFound` for a nonexistent (or, with a
    /// `restriction`, restricted) item.
    pub async fn get(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<OverrideDetail, ServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        media_item::find_by_id(&self.pool, item_id.clone()).await?;

        let (provider, overrides) = tokio::try_join!(
            mariner_db::models::media_metadata::find_optional_by_media_item_id(
                &self.pool,
                item_id.clone()
            ),
            metadata_override::find_by_media_item_id(&self.pool, item_id),
        )?;

        Ok(OverrideDetail {
            provider,
            overrides,
        })
    }

    /// Apply (create or update) a manual override for one field.
    ///
    /// Returns `ModelError::MediaItemNotFound` for a nonexistent (or, with a
    /// `restriction`, restricted) item, and `InvalidFieldName` /
    /// `InvalidFieldValue` (422) for an unsupported field or a malformed value.
    pub async fn apply(
        &self,
        item_id: ItemId,
        field_name: &str,
        value: &str,
        restriction: Option<&ContentRestriction>,
    ) -> Result<MetadataOverride, ServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        media_item::find_by_id(&self.pool, item_id.clone()).await?;

        let override_row = metadata_override::apply_override(
            self.wa()?,
            &self.pool,
            &ApplyOverride {
                media_item_id: item_id.clone(),
                field_name: field_name.to_owned(),
                override_value: value.to_owned(),
            },
        )
        .await?;
        tracing::info!(
            item_id = %item_id,
            field = %field_name,
            value = %value,
            "metadata override applied"
        );
        Ok(override_row)
    }

    /// Clear (revert) a manual override for one field, falling back to the
    /// provider value. Idempotent.
    ///
    /// Returns `ModelError::MediaItemNotFound` for a nonexistent (or, with a
    /// `restriction`, restricted) item, and `InvalidFieldName` (422) for an
    /// unsupported field.
    pub async fn clear(
        &self,
        item_id: ItemId,
        field_name: &str,
        restriction: Option<&ContentRestriction>,
    ) -> Result<(), ServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        media_item::find_by_id(&self.pool, item_id.clone()).await?;
        metadata_override::clear_override(self.wa()?, item_id.clone(), field_name).await?;
        tracing::info!(
            item_id = %item_id,
            field = %field_name,
            "metadata override cleared"
        );
        Ok(())
    }
}
