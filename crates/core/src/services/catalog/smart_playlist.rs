//! Smart playlist service — saved browse queries evaluated at read time.
//!
//! One business capability: saved, rule-based playlists over the current
//! library state. A playlist stores exactly what a live browse sends — a
//! `FilterNode` tree and an ordered sort-key list — and is evaluated by the
//! shared browse engine, so it can express everything live browsing can and
//! can never drift from it.

use crate::services::browse::{BrowseService, PaginatedLibraryResult};
use crate::services::viewer::Viewer;
use crate::services::ServiceError;
use crate::util;
use crate::SmartPlaylistId;
use mariner_db::models::browse_query::{
    parse_sort_keys, serialize_sort_keys, validate_filter_node, BrowseQuery, BrowseScope,
    FilterNode, SortKey,
};
use mariner_db::models::error::ModelError;
use mariner_db::models::smart_playlist::{self, NewSmartPlaylist, SmartPlaylist};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// Smart playlist capability.
#[derive(Clone)]
pub struct SmartPlaylistService {
    pool: SqlitePool,
    browse: BrowseService,
    write_actor: Option<WriteActorHandle>,
}

impl SmartPlaylistService {
    /// Create a smart playlist service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            browse: BrowseService::new(pool.clone()),
            pool,
            write_actor: None,
        }
    }

    /// Attach the application's shared browse engine (the service is
    /// constructed with a private one so tests can build it standalone).
    pub fn with_browse(mut self, browse: BrowseService) -> Self {
        self.browse = browse;
        self
    }

    /// Attach the handle. Called from main.rs after AppState construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Create a playlist for the authenticated user, validating its filter
    /// tree before anything touches the DB.
    pub async fn create(
        &self,
        viewer: &Viewer,
        name: &str,
        filter: Option<FilterNode>,
        sorts: &[SortKey],
    ) -> Result<SmartPlaylist, ServiceError> {
        let now = util::now_secs()?;
        validate_filter_node_opt(filter.as_ref())?;

        let owner = viewer.user_id.clone().ok_or(ModelError::InvalidModel(
            "smart playlists require an authenticated viewer",
        ))?;
        let new = NewSmartPlaylist::builder()
            .owner_user_id(owner)
            .name(name.to_owned())
            .rules(filter_to_json(filter.as_ref())?)
            .sorts(non_empty_sorts(sorts))
            .created_at(now)
            .updated_at(now)
            .build()?;

        let playlist = smart_playlist::insert(self.wa()?, &new).await?;
        tracing::info!(
            playlist_id = %playlist.id,
            name = %playlist.name,
            "smart playlist created"
        );
        Ok(playlist)
    }

    /// List the user's playlists, newest first.
    pub async fn list(&self, viewer: &Viewer) -> Result<Vec<SmartPlaylist>, ServiceError> {
        let user_id = viewer.user_id.clone().ok_or(ModelError::InvalidModel(
            "smart playlists require an authenticated viewer",
        ))?;
        Ok(smart_playlist::find_by_owner_id(&self.pool, user_id).await?)
    }

    /// Get one playlist by id, enforcing ownership (admins may read any).
    pub async fn get(
        &self,
        id: SmartPlaylistId,
        viewer: &Viewer,
    ) -> Result<SmartPlaylist, ServiceError> {
        let playlist = smart_playlist::find_by_id(&self.pool, id.clone()).await?;
        assert_owned(&playlist, viewer)?;
        Ok(playlist)
    }

    /// Full replace of a playlist's definition (PUT semantics): name, filter
    /// tree, and sort keys. Validated on every write.
    pub async fn update(
        &self,
        id: SmartPlaylistId,
        viewer: &Viewer,
        name: &str,
        filter: Option<FilterNode>,
        sorts: &[SortKey],
    ) -> Result<SmartPlaylist, ServiceError> {
        let now = util::now_secs()?;
        let existing = smart_playlist::find_by_id(&self.pool, id.clone()).await?;
        assert_owned(&existing, viewer)?;
        validate_filter_node_opt(filter.as_ref())?;

        let playlist = smart_playlist::update(
            &self.pool,
            self.wa()?,
            id.clone(),
            name,
            &filter_to_json(filter.as_ref())?,
            non_empty_sorts(sorts).as_deref(),
            now,
        )
        .await?;
        tracing::info!(
            playlist_id = %id,
            name = %playlist.name,
            "smart playlist updated"
        );
        Ok(playlist)
    }

    /// Delete a playlist by id, enforcing ownership (admins may delete any).
    pub async fn delete(&self, id: SmartPlaylistId, viewer: &Viewer) -> Result<(), ServiceError> {
        let existing = smart_playlist::find_by_id(&self.pool, id.clone()).await?;
        assert_owned(&existing, viewer)?;
        smart_playlist::delete(self.wa()?, id.clone()).await?;
        tracing::info!(playlist_id = %id, "smart playlist deleted");
        Ok(())
    }

    /// Evaluate a playlist at read time through the shared browse engine —
    /// the same predicate, ordering, and viewer gating every live listing
    /// uses, so a page and its total can never drift. Never materialized.
    pub async fn evaluate(
        &self,
        id: SmartPlaylistId,
        offset: i64,
        limit: i64,
        viewer: &Viewer,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        let playlist = smart_playlist::find_by_id(&self.pool, id).await?;
        assert_owned(&playlist, viewer)?;

        let filter = filter_from_json(&playlist.rules.0)?;
        let sorts = playlist
            .sorts
            .as_deref()
            .map(|value| {
                parse_sort_keys(value).ok_or(ModelError::InvalidModel(
                    "stored smart playlist sort keys are invalid",
                ))
            })
            .transpose()?
            .unwrap_or_default();

        let query = BrowseQuery {
            scope: BrowseScope::All,
            filter,
            sorts,
            offset,
            limit,
        };
        self.browse.query_entries(&query, viewer).await
    }
}

/// Parse a stored `rules` blob into a filter tree; a JSON `null` is the
/// match-everything playlist.
fn filter_from_json(value: &serde_json::Value) -> Result<Option<FilterNode>, ServiceError> {
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value.clone())
        .map(Some)
        .map_err(|_| ModelError::InvalidModel("stored smart playlist rules are invalid").into())
}

/// Serialize a filter tree for storage; `None`/empty stores JSON `null`.
fn filter_to_json(filter: Option<&FilterNode>) -> Result<serde_json::Value, ServiceError> {
    match filter {
        None => Ok(serde_json::Value::Null),
        Some(node) => serde_json::to_value(node)
            .map_err(|_| ModelError::InvalidModel("rules must be valid JSON").into()),
    }
}

fn validate_filter_node_opt(filter: Option<&FilterNode>) -> Result<(), ServiceError> {
    match filter {
        Some(node) => Ok(validate_filter_node(node)?),
        None => Ok(()),
    }
}

/// Store the sort list only when it has keys (an empty list means "engine
/// default", stored as NULL).
fn non_empty_sorts(sorts: &[SortKey]) -> Option<String> {
    (!sorts.is_empty()).then(|| serialize_sort_keys(sorts))
}

/// Ownership guard: a playlist is private to its owner (admins may manage any).
fn assert_owned(playlist: &SmartPlaylist, viewer: &Viewer) -> Result<(), ServiceError> {
    let user_id = viewer.user_id.as_ref().ok_or(ModelError::InvalidModel(
        "smart playlists require an authenticated viewer",
    ))?;
    if viewer.is_admin || playlist.owner_user_id == *user_id {
        return Ok(());
    }
    // Same no-existence-leak rule as the rest of the content surfaces.
    Err(ModelError::SmartPlaylistNotFound(playlist.id.to_string()).into())
}
