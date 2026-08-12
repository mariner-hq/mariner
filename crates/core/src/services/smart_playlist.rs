//! Smart playlist service — rule-based playlists evaluated at read time
//! (MAR-026, ADR-022/027).
//!
//! One business capability: saved, rule-based queries over the current
//! library state. The service owns rule validation/normalization (create-time
//! rejection of bad rules) and the parse of stored rules back into typed
//! [`SmartPlaylistRule`]s at evaluation; the repository owns the SQL.

use crate::domain::SmartPlaylistId;
use crate::models::error::ModelError;
use crate::models::library::LibraryType;
use crate::models::smart_playlist::{
    self, NewSmartPlaylist, SmartPlaylist, SmartPlaylistRule, SmartPlaylistSort,
};
use crate::models::user::User;
use crate::parental::ContentRestriction;
use crate::services::browse::{enrich_items, PaginatedItemsResult};
use crate::services::playback::PlaybackService;
use crate::services::ServiceError;
use crate::util;
use crate::write_actor::WriteActorHandle;
use sqlx::types::Json;
use sqlx::SqlitePool;
use std::str::FromStr;

/// Smart playlist capability (ADR-027).
#[derive(Clone)]
pub struct SmartPlaylistService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl SmartPlaylistService {
    /// Create a smart playlist service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// Attach the handle. Called from main.rs after AppState construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> &WriteActorHandle {
        self.write_actor
            .as_ref()
            .expect("write_actor not set — call with_write_actor() before any write")
    }

    /// The single default owner account (MAR-025). Playlists attach to this
    /// user until MAR-033/034 introduce real accounts; reuses the idempotent
    /// owner-ensuring helper rather than duplicating owner creation.
    async fn owner(&self) -> Result<User, ServiceError> {
        PlaybackService::new(self.pool.clone())
            .with_write_actor(self.wa().clone())
            .ensure_default_owner()
            .await
    }

    /// Create a playlist for the default owner, validating and normalizing
    /// its rules before anything touches the DB.
    pub async fn create(
        &self,
        name: &str,
        rules: Vec<SmartPlaylistRule>,
        sort_order: Option<SmartPlaylistSort>,
    ) -> Result<SmartPlaylist, ServiceError> {
        let owner = self.owner().await?;
        let now = util::now_secs()?;
        let rules = validate_and_normalize(rules)?;

        let new = NewSmartPlaylist::builder()
            .owner_user_id(owner.id)
            .name(name.to_owned())
            .rules(rules)
            .sort_order(sort_order.map(SmartPlaylistSort::as_str).map(str::to_owned))
            .created_at(now)
            .updated_at(now)
            .build()?;

        let playlist = smart_playlist::insert(self.wa(), &new).await?;
        tracing::info!(
            playlist_id = %playlist.id,
            name = %playlist.name,
            "smart playlist created"
        );
        Ok(playlist)
    }

    /// List the default owner's playlists, newest first.
    pub async fn list(&self) -> Result<Vec<SmartPlaylist>, ServiceError> {
        let owner = self.owner().await?;
        Ok(smart_playlist::find_by_owner_id(&self.pool, owner.id).await?)
    }

    /// Get one playlist by id.
    pub async fn get(&self, id: SmartPlaylistId) -> Result<SmartPlaylist, ServiceError> {
        Ok(smart_playlist::find_by_id(&self.pool, id).await?)
    }

    /// Full replace of a playlist's definition (PUT semantics): name, rules,
    /// and sort order. Rules are re-validated on every write.
    pub async fn update(
        &self,
        id: SmartPlaylistId,
        name: &str,
        rules: Vec<SmartPlaylistRule>,
        sort_order: Option<SmartPlaylistSort>,
    ) -> Result<SmartPlaylist, ServiceError> {
        let now = util::now_secs()?;
        let rules = validate_and_normalize(rules)?;

        let playlist = smart_playlist::update(
            &self.pool,
            self.wa(),
            id.clone(),
            name,
            &Json(rules),
            sort_order.map(SmartPlaylistSort::as_str),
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

    /// Delete a playlist by id.
    pub async fn delete(&self, id: SmartPlaylistId) -> Result<(), ServiceError> {
        smart_playlist::delete(self.wa(), id.clone()).await?;
        tracing::info!(playlist_id = %id, "smart playlist deleted");
        Ok(())
    }

    /// Evaluate a playlist at read time: run its saved rules against the
    /// current DB state, sorted and paginated, with the same batch enrichment
    /// as every other item-returning listing. Never materialized — every
    /// evaluation re-runs the query.
    /// `restriction` (MAR-034) excludes restricted items at the query layer.
    pub async fn evaluate(
        &self,
        id: SmartPlaylistId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        let playlist = smart_playlist::find_by_id(&self.pool, id).await?;

        // Re-parse the stored JSON into typed rules. Corruption is
        // impossible through the API (create-time validation + the schema's
        // json_valid CHECK); a parse failure here means manual DB tampering.
        let rules: Vec<SmartPlaylistRule> = serde_json::from_value(playlist.rules.0.clone())
            .map_err(|_| ModelError::InvalidModel("stored smart playlist rules are invalid"))?;
        let sort = match playlist.sort_order.as_deref() {
            Some(s) => SmartPlaylistSort::from_stored_str(s).ok_or(ModelError::InvalidModel(
                "stored smart playlist sort order is invalid",
            ))?,
            None => SmartPlaylistSort::default(),
        };
        let now = util::now_secs()?;

        let params = smart_playlist::EvaluateSmartPlaylistParams {
            filter: smart_playlist::SmartPlaylistFilter {
                rules: &rules,
                owner_user_id: playlist.owner_user_id,
                now,
            },
            sort,
            offset,
            limit,
        };

        let (total, items) = tokio::try_join!(
            smart_playlist::count_matching_items(&self.pool, &params.filter, restriction),
            smart_playlist::find_matching_items(&self.pool, &params, restriction),
        )?;
        let items = enrich_items(&self.pool, self.wa(), items).await?;

        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }
}

/// Validate rule semantics and normalize for canonical storage.
///
/// Genre and library-type values are lowercased and trimmed (names are stored
/// lowercase per MAR-024); title values are trimmed (but not lowercased — titles
/// are stored as-is). Empty multi-values and impossible values are rejected
/// here — before any DB write — so read-time evaluation only ever sees rules
/// this codebase can turn into SQL. `rules == []` (match-everything) is allowed.
fn validate_and_normalize(
    rules: Vec<SmartPlaylistRule>,
) -> Result<serde_json::Value, ServiceError> {
    let normalized = rules
        .into_iter()
        .map(|rule| match rule {
            SmartPlaylistRule::Genre { operator, value } => {
                let value: Vec<String> =
                    value.into_iter().map(|v| v.trim().to_lowercase()).collect();
                if value.is_empty() {
                    return Err(ModelError::InvalidModel(
                        "genre rule requires at least one value",
                    ));
                }
                if value.iter().any(|v| v.is_empty()) {
                    return Err(ModelError::InvalidModel(
                        "genre rule values must not be empty",
                    ));
                }
                Ok(SmartPlaylistRule::Genre { operator, value })
            }
            SmartPlaylistRule::Year { .. }
            | SmartPlaylistRule::Rating { .. }
            | SmartPlaylistRule::Watched { .. } => Ok(rule),
            SmartPlaylistRule::AddedWithinDays { value } => {
                if value <= 0 {
                    return Err(ModelError::InvalidModel(
                        "added_within_days must be a positive number of days",
                    ));
                }
                Ok(rule)
            }
            SmartPlaylistRule::LibraryType { operator, value } => {
                let value = value.trim().to_lowercase();
                if LibraryType::from_str(&value).is_err() {
                    return Err(ModelError::InvalidModel(
                        "invalid library_type value (expected movie, tv, music, or other)",
                    ));
                }
                Ok(SmartPlaylistRule::LibraryType { operator, value })
            }
            SmartPlaylistRule::Title { ref value } => {
                let value = value.trim().to_owned();
                if value.is_empty() {
                    return Err(ModelError::InvalidModel(
                        "title rule value must not be empty",
                    ));
                }
                Ok(SmartPlaylistRule::Title { value })
            }
        })
        .collect::<Result<Vec<SmartPlaylistRule>, ModelError>>()?;

    serde_json::to_value(normalized)
        .map_err(|_| ServiceError::Repository(ModelError::InvalidModel("rules must be valid JSON")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_rule_trims_whitespace() {
        let rules = vec![SmartPlaylistRule::Title {
            value: "  The  ".to_owned(),
        }];
        let value = validate_and_normalize(rules).expect("title rule should normalize");

        let parsed: Vec<SmartPlaylistRule> =
            serde_json::from_value(value).expect("normalized rules should be valid JSON");
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed[0],
            SmartPlaylistRule::Title {
                value: "The".to_owned()
            }
        );
    }

    #[test]
    fn title_rule_rejects_empty_after_trim() {
        let rules = vec![SmartPlaylistRule::Title {
            value: "   ".to_owned(),
        }];
        let err = validate_and_normalize(rules).unwrap_err();
        let msg = format!("{err}");
        assert!(
            msg.contains("title rule value must not be empty"),
            "expected empty-title rejection, got: {msg}"
        );
    }
}
