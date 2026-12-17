//! Unified pending-enrichment query: one paginated list across movie items and
//! TV shows, so the admin review table and the bulk-enrichment filter share one
//! definition of "pending".
//!
//! Vanished files are deliberately excluded — they have no metadata to
//! enrich. The buckets here are the metadata-side ones: `missing` (no provider
//! row), `fallback` (filename-title fallback), `needs_review` (ambiguous match
//! flagged for an admin), and `unmatched` (no provider match and no artwork).

use crate::LibraryId;
use crate::models::error::ModelError;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Which media kind a pending row describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingKind {
    Movie,
    Tv,
}

impl PendingKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Tv => "tv",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "movie" => Some(Self::Movie),
            "tv" => Some(Self::Tv),
            _ => None,
        }
    }
}

/// Why a row needs enrichment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingBucket {
    Missing,
    NeedsReview,
    Fallback,
    Unmatched,
}

impl PendingBucket {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::NeedsReview => "needs_review",
            Self::Fallback => "fallback",
            Self::Unmatched => "unmatched",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "missing" => Some(Self::Missing),
            "needs_review" => Some(Self::NeedsReview),
            "fallback" => Some(Self::Fallback),
            "unmatched" => Some(Self::Unmatched),
            _ => None,
        }
    }
}

/// Optional filters shared by the pending list and the bulk filter request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingMetadataFilter {
    pub library_id: Option<LibraryId>,
    pub kind: Option<PendingKind>,
    pub bucket: Option<PendingBucket>,
}

/// One row in the unified pending list. `id` is an item or show id depending on
/// `kind`; the caller parses it into the matching typed id.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct PendingMetadataRow {
    pub id: String,
    /// `"item"` or `"show"`.
    pub kind: String,
    pub title: String,
    /// Full file path for items; `None` for shows (no single file).
    pub path: Option<String>,
    pub library_id: LibraryId,
    pub library_name: String,
    /// `"movie"` or `"tv"`.
    pub media_type: String,
    /// `"missing"` | `"needs_review"` | `"fallback"` | `"unmatched"`.
    pub bucket: String,
    /// Item or show has no poster (a matched row missing artwork still needs
    /// an admin's attention).
    pub missing_poster: bool,
    /// Show-only: present episodes with missing/fallback/needs-review metadata.
    pub incomplete_episodes: i64,
    /// Show-only: episodes flagged needs-review.
    pub flagged_episodes: i64,
    /// Show-only: episodes stuck on a filename fallback.
    pub fallback_episodes: i64,
}

impl PendingMetadataRow {
    pub fn is_show(&self) -> bool {
        self.kind == "show"
    }

    /// Human-readable bucketing detail for the review table. Shows fold the
    /// poster and episode counts the same way the show health row does; a
    /// matched movie missing its poster reports that as its reason.
    pub fn reason(&self) -> Option<String> {
        if !self.is_show() {
            return self.missing_poster.then(|| "missing poster".to_owned());
        }
        let mut parts: Vec<String> = Vec::new();
        if self.missing_poster {
            parts.push("missing poster".to_owned());
        }
        if self.incomplete_episodes > 0 {
            parts.push(format!(
                "{} episode{} without metadata",
                self.incomplete_episodes,
                if self.incomplete_episodes == 1 {
                    ""
                } else {
                    "s"
                }
            ));
        }
        if self.flagged_episodes > 0 {
            parts.push(format!(
                "{} episode{} flagged for review",
                self.flagged_episodes,
                if self.flagged_episodes == 1 { "" } else { "s" }
            ));
        }
        if self.fallback_episodes > 0 {
            parts.push(format!(
                "{} episode{} on filename fallback",
                self.fallback_episodes,
                if self.fallback_episodes == 1 { "" } else { "s" }
            ));
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" · "))
        }
    }
}

/// SQL shared by the list and count queries: one CTE with a uniform shape for
/// movie items and TV-show rollups.
fn push_pending_cte(qb: &mut QueryBuilder<Sqlite>, bucket: Option<PendingBucket>) {
    // Unmatched overlaps the review buckets. Select it independently so a show
    // with flagged episodes remains discoverable under both filters.
    if bucket == Some(PendingBucket::Unmatched) {
        qb.push(
            "WITH pending AS (SELECT mi.id, 'item' AS kind, \
            COALESCE(ov.override_value, mm.title, mi.path) AS title, mi.path, \
            l.id AS library_id, l.name AS library_name, l.type AS media_type, \
            'unmatched' AS bucket, 0 AS missing_poster, 0 AS incomplete_episodes, \
            0 AS flagged_episodes, 0 AS fallback_episodes, mi.updated_at AS sort_at",
        );
        crate::models::media_item::push_unmatched_items(qb, true);
        qb.push(
            " UNION ALL SELECT ts.id, 'show', ts.title, NULL, l.id, l.name, \
            'tv', 'unmatched', 0, 0, 0, 0, ts.updated_at",
        );
        crate::models::tv_show::push_unmatched_shows(qb);
        qb.push(") ");
        return;
    }
    qb.push(
        "WITH pending AS ( \
         SELECT mi.id AS id, 'item' AS kind, \
                COALESCE(mm.title, mi.path) AS title, \
                mi.path AS path, \
                l.id AS library_id, l.name AS library_name, \
                l.type AS media_type, \
                CASE WHEN mm.needs_review = 1 THEN 'needs_review' \
                     WHEN mm.provider = 'fallback' THEN 'fallback' \
                     ELSE 'missing' END AS bucket, \
                (mm.id IS NOT NULL AND mm.poster_url IS NULL) AS missing_poster, \
                0 AS incomplete_episodes, \
                0 AS flagged_episodes, \
                0 AS fallback_episodes, \
                mi.updated_at AS sort_at \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE l.type = 'movie' AND mi.missing_since IS NULL \
           AND (mm.id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1 \
                OR mm.poster_url IS NULL) \
         UNION ALL \
         SELECT s.id AS id, 'show' AS kind, \
                s.title AS title, \
                NULL AS path, \
                l.id AS library_id, l.name AS library_name, \
                'tv' AS media_type, \
                CASE WHEN EXISTS (SELECT 1 FROM tv_seasons tvs \
                                    JOIN media_items mi ON mi.season_id = tvs.id \
                                    JOIN media_metadata mm ON mm.media_item_id = mi.id \
                                   WHERE tvs.show_id = s.id AND mi.missing_since IS NULL \
                                     AND mm.needs_review = 1) \
                          THEN 'needs_review' \
                     WHEN EXISTS (SELECT 1 FROM tv_seasons tvs \
                                    JOIN media_items mi ON mi.season_id = tvs.id \
                                    JOIN media_metadata mm ON mm.media_item_id = mi.id \
                                   WHERE tvs.show_id = s.id AND mi.missing_since IS NULL \
                                     AND mm.provider = 'fallback' \
                                     AND mm.needs_review = 0) \
                          THEN 'fallback' \
                     ELSE 'missing' END AS bucket, \
                (s.poster_url IS NULL) AS missing_poster, \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mi.missing_since IS NULL \
                    AND (mm.media_item_id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1)) AS incomplete_episodes, \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mi.missing_since IS NULL \
                    AND mm.needs_review = 1) AS flagged_episodes, \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mi.missing_since IS NULL \
                    AND mm.provider = 'fallback' AND mm.needs_review = 0) AS fallback_episodes, \
                s.updated_at AS sort_at \
         FROM tv_shows s \
         JOIN libraries l ON l.id = s.library_id \
         WHERE l.type = 'tv' \
           AND (s.poster_url IS NULL OR EXISTS ( \
                 SELECT 1 FROM tv_seasons tvs \
                 JOIN media_items mi ON mi.season_id = tvs.id \
                 LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                 WHERE tvs.show_id = s.id AND mi.missing_since IS NULL \
                   AND (mm.media_item_id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1))) \
         ) ",
    );
}

fn push_filter(qb: &mut QueryBuilder<Sqlite>, filter: &PendingMetadataFilter) {
    qb.push(" WHERE 1 = 1");
    if let Some(library_id) = &filter.library_id {
        qb.push(" AND library_id = ");
        qb.push_bind(library_id.clone());
    }
    if let Some(kind) = filter.kind {
        qb.push(" AND media_type = ");
        qb.push_bind(kind.as_str());
    }
    if let Some(bucket) = filter.bucket {
        qb.push(" AND bucket = ");
        qb.push_bind(bucket.as_str());
    }
}

/// One page of pending metadata rows, newest first. `limit == 0` returns every
/// row (the bulk/agent path); callers must opt in explicitly.
pub async fn list(
    pool: &SqlitePool,
    filter: &PendingMetadataFilter,
    limit: i64,
    offset: i64,
) -> Result<Vec<PendingMetadataRow>, ModelError> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_pending_cte(&mut qb, filter.bucket);
    qb.push(
        "SELECT id, kind, title, path, library_id, library_name, media_type, bucket, \
                missing_poster, incomplete_episodes, flagged_episodes, fallback_episodes \
         FROM pending",
    );
    push_filter(&mut qb, filter);
    qb.push(" ORDER BY sort_at DESC, id");
    if limit > 0 {
        qb.push(" LIMIT ");
        qb.push_bind(limit);
        qb.push(" OFFSET ");
        qb.push_bind(offset);
    }
    qb.build_query_as::<PendingMetadataRow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// True bucket total across all pages.
pub async fn count(pool: &SqlitePool, filter: &PendingMetadataFilter) -> Result<i64, ModelError> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_pending_cte(&mut qb, filter.bucket);
    qb.push("SELECT COUNT(*) FROM pending");
    push_filter(&mut qb, filter);
    let row: (i64,) = qb
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

#[cfg(test)]
mod tests;
