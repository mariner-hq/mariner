use super::*;

/// A missing-metadata health entry — a media item path or a TV show label.
/// These have no resolved richer title, so the `title` carries the display
/// label (the file path for items, the show title for shows).
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataHealthItemResponse {
    pub id: String,
    /// Display label — the file path for media items, the show title for shows.
    pub title: String,
    /// Full library path of the media item, original file name included — the
    /// reliable identity when the matched title is wrong. `null` for TV shows,
    /// which have no single file.
    pub path: Option<String>,
    /// The item's media type — `"movie"` or `"music"` (a track has an album).
    /// Lets the manual-resolve dialog preselect the right default provider.
    pub media_type: String,
    /// Why a TV show is in its bucket — e.g. "missing poster",
    /// "3 episodes without metadata", "2 episodes flagged for review".
    /// `null` for media items (their bucket implies the reason).
    pub reason: Option<String>,
    /// Which needs-review bucket an item row came from — `needs_review` |
    /// `fallback` | `missing`. `null` for TV shows and for the legacy
    /// aggregate health buckets (there the section implies the bucket).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
}

impl MetadataHealthItemResponse {
    /// Media item — the display label is the resolved metadata title when
    /// present, else the file path (missing-metadata items have no title).
    pub fn from_missing_item(i: &mariner_core::HealthItem) -> Self {
        Self::from_item_with_bucket(i, None)
    }

    /// Media item from the unified needs-review list — carries its bucket
    /// (`needs_review` | `fallback` | `missing`) for the row badge.
    pub fn from_item_with_bucket(i: &mariner_core::HealthItem, bucket: Option<&str>) -> Self {
        MetadataHealthItemResponse {
            id: i.id.to_string(),
            title: i.title.clone().unwrap_or_else(|| i.path.clone()),
            path: Some(i.path.clone()),
            media_type: if i.is_track { "music" } else { "movie" }.to_owned(),
            reason: None,
            bucket: bucket.map(str::to_owned),
        }
    }

    /// Show missing metadata — the show title, plus why it's flagged.
    pub fn from_missing_show(s: &mariner_core::ShowHealthItem) -> Self {
        MetadataHealthItemResponse {
            id: s.id.to_string(),
            title: s.title.clone(),
            path: None,
            media_type: "tv".to_owned(),
            reason: (!s.reason.is_empty()).then(|| s.reason.clone()),
            bucket: None,
        }
    }
}

/// A missing-metadata subgroup (media items / TV shows), with its true total
/// and a capped list of members.
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataHealthGroupResponse {
    pub count: i64,
    pub items: Vec<MetadataHealthItemResponse>,
}

/// The health report's missing-metadata section — media items and TV shows
/// that have not been enriched yet. TV seasons/episodes are not surfaced
/// separately: a show's incomplete seasons and episodes roll up into the
/// show-level "missing enrichment" entry, so the admin manages TV enrichment
/// at the show level.
#[derive(Debug, Serialize, ToSchema)]
pub struct MissingMetadataResponse {
    /// Media items (movies + tracks; non-TV) with no provider-metadata row.
    pub items: MetadataHealthGroupResponse,
    /// TV shows missing enrichment (no show metadata, an incomplete season, or
    /// an incomplete episode).
    pub shows: MetadataHealthGroupResponse,
}

impl MetadataHealthGroupResponse {
    /// Build a missing-metadata subgroup from its true total + mapped rows.
    pub fn new(count: i64, items: Vec<MetadataHealthItemResponse>) -> Self {
        MetadataHealthGroupResponse { count, items }
    }
}

impl MissingMetadataResponse {
    /// Assemble the missing-metadata subgroups (media items / TV shows).
    pub fn new(items: MetadataHealthGroupResponse, shows: MetadataHealthGroupResponse) -> Self {
        MissingMetadataResponse { items, shows }
    }
}

/// A generic health-bucket split into non-TV media items and whole TV shows.
/// Used for the needs-review and fallback buckets: episodes roll up into their
/// show (via EXISTS on the episode metadata), so the admin reviews/fixes the
/// whole show once rather than every episode row. Structurally identical to
/// [`MissingMetadataResponse`] (`items` + `shows`).
#[derive(Debug, Serialize, ToSchema)]
pub struct BucketSplitResponse {
    /// Non-TV media items (movies + tracks) in the bucket.
    pub items: MetadataHealthGroupResponse,
    /// Whole TV shows in the bucket (episodes rolled up).
    pub shows: MetadataHealthGroupResponse,
}

impl BucketSplitResponse {
    /// Assemble a split bucket from its media-items and TV-shows subgroups.
    pub fn new(items: MetadataHealthGroupResponse, shows: MetadataHealthGroupResponse) -> Self {
        BucketSplitResponse { items, shows }
    }
}
