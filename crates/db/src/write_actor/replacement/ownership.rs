//! Explicit Apply only. Mixed rows are reset by field; dependent rows are
//! replaced by owner. Neither operation deletes the underlying file or entity.
use super::LibraryType;
use sqlx::{QueryBuilder, Sqlite};

#[cfg(test)]
mod schema_tests;

#[derive(Clone, Copy)]
pub(super) enum Target<'a> {
    Show,
    Season,
    Item(&'a LibraryType),
}

impl Target<'_> {
    fn entity(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::Season => "season",
            Self::Item(LibraryType::Tv) => "episode",
            Self::Item(library) => library.as_str(),
        }
    }

    fn owner(self) -> &'static str {
        match self {
            Self::Show => "show_id",
            Self::Season => "season_id",
            Self::Item(_) => "media_item_id",
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    Stable,
    File,
    Provider,
    DerivedScore,
    Title,
    Review,
    MusicLink,
}

impl Field {
    fn reset(self, target: Target<'_>) -> Option<&'static str> {
        match self {
            Self::Stable | Self::File => None,
            Self::Provider | Self::DerivedScore => Some("NULL"),
            Self::Title => Some("''"),
            Self::Review => Some("1"),
            Self::MusicLink => matches!(target, Target::Item(LibraryType::Music)).then_some("NULL"),
        }
    }
}

type Fields = &'static [(Field, &'static str)];
use Field::*;

// title_key is the scan grouping key, not a normalization of the new title.
const SHOW: Fields = &[
    (Stable, "id library_id created_at updated_at"),
    (File, "title_key"),
    (Title, "title"),
    (
        Provider,
        "provider_id provider poster_url overview year content_rating status
        original_language original_country first_aired last_aired next_aired average_runtime
        slug score original_network backdrop_url",
    ),
    (DerivedScore, "mariner_score mariner_popularity"),
];
const SEASON: Fields = &[
    (Stable, "id show_id created_at updated_at"),
    (File, "season_number"),
    (
        Provider,
        "provider_id name poster_url overview year air_date image_url backdrop_url",
    ),
];
const ITEM: Fields = &[
    (Stable, "id library_id created_at updated_at"),
    (
        File,
        "path size mtime missing_since season_id episode_number track_number device_id inode",
    ),
    (MusicLink, "album_id"),
];
const METADATA: Fields = &[
    (Stable, "id media_item_id created_at updated_at"),
    (Title, "title"),
    (Review, "needs_review"),
    (
        Provider,
        "year runtime overview poster_url provider provider_id release_date vote_average
        vote_count content_rating air_date still_url tagline budget revenue status original_language
        original_country absolute_number finale_type production_code episode_type backdrop_url
        franchise_id movie_match_evidence",
    ),
    (DerivedScore, "mariner_score mariner_popularity"),
];

#[derive(Clone, Copy)]
enum Rule {
    Reset {
        owner: &'static str,
        key: &'static str,
        fields: Fields,
    },
    Links(&'static str),
    Artwork(&'static str),
    Registry,
    Manual,
    FileData,
    Shared,
    UserState,
    Derived,
}

use Rule::*;

// Whole-row policies include the entire payload. New mixed ownership requires
// a distinct rule, never an exception inside an enrichment upsert.
const POLICY: &[(&str, Rule)] = &[
    ("tv_show_images", Artwork("show_id")),
    ("tv_show_trailers", Links("show_id")),
    ("tv_season_images", Artwork("season_id")),
    ("tv_season_trailers", Links("season_id")),
    ("media_item_images", Artwork("media_item_id")),
    ("media_item_trailers", Links("media_item_id")),
    ("media_item_genres", Links("media_item_id")),
    ("media_item_cast", Links("media_item_id")),
    ("media_item_crew", Links("media_item_id")),
    ("media_item_companies", Links("media_item_id")),
    ("provider_ids", Registry),
    ("provider_scores", Registry),
    ("metadata_translations", Registry),
    ("alternate_titles", Registry),
    ("metadata_refresh_state", Registry),
    (
        "tv_shows",
        Reset {
            owner: "show_id",
            key: "id",
            fields: SHOW,
        },
    ),
    (
        "tv_seasons",
        Reset {
            owner: "season_id",
            key: "id",
            fields: SEASON,
        },
    ),
    (
        "media_items",
        Reset {
            owner: "media_item_id",
            key: "id",
            fields: ITEM,
        },
    ),
    (
        "media_metadata",
        Reset {
            owner: "media_item_id",
            key: "media_item_id",
            fields: METADATA,
        },
    ),
    ("metadata_overrides", Manual),
    ("media_audio_tracks", FileData),
    ("media_markers", FileData),
    ("media_technical_info", FileData),
    ("media_probe_state", FileData),
    ("marker_analysis", FileData),
    ("scan_collisions", FileData),
    ("subtitles", FileData),
    ("trickplay_data", FileData),
    ("albums", Shared),
    ("artists", Shared),
    ("companies", Shared),
    ("genres", Shared),
    ("people", Shared),
    ("people_images", Shared),
    ("person_translations", Shared),
    ("collection_items", UserState),
    ("downloads", UserState),
    ("playback_state", UserState),
    ("playback_sync", UserState),
    ("playback_watch_months", UserState),
    ("share_tokens", UserState),
    ("user_favorites", UserState),
    // Reconciled by execute_enrich_show_finish and search index triggers.
    ("show_provider_episode_gaps", Derived),
    ("search_index", Derived),
    ("search_index_rows", Derived),
    ("search_vocab", Derived),
];

/// Use the same ownership predicate on DELETE and on a conflicting URL:
/// otherwise an incoming provider could silently take over a preserved row.
pub(in crate::write_actor) fn artwork_filter(table: &str) -> &'static str {
    if table == "media_item_images" {
        "media_item_images.provider <> 'nfo' AND NOT EXISTS \
         (SELECT 1 FROM metadata_overrides o WHERE o.media_item_id = media_item_images.media_item_id \
          AND o.field_name = media_item_images.kind || '_url' AND o.override_value = media_item_images.url)"
    } else {
        "provider <> 'nfo'"
    }
}

pub(super) fn cleanup(target: Target<'_>) -> impl Iterator<Item = QueryBuilder<Sqlite>> {
    POLICY.iter().filter_map(move |&(table, rule)| {
        let owner = target.owner();
        match rule {
            Reset {
                owner: scope,
                key,
                fields,
            } if scope == owner => {
                let mut assignments = fields
                    .iter()
                    .flat_map(|(field, columns)| {
                        columns
                            .split_ascii_whitespace()
                            .filter_map(move |name| field.reset(target).map(|value| (name, value)))
                    })
                    .peekable();
                assignments.peek()?;
                let mut query = QueryBuilder::new(format!("UPDATE {table} SET "));
                let mut set = query.separated(", ");
                for (name, value) in assignments {
                    set.push(format_args!("{name}={value}"));
                }
                query.push(format_args!(" WHERE {key}"));
                Some(query)
            }
            Links(key) if key == owner => Some(QueryBuilder::new(format!(
                "DELETE FROM {table} WHERE {key}"
            ))),
            Artwork(key) if key == owner => Some(QueryBuilder::new(format!(
                "DELETE FROM {table} WHERE {} AND {key}",
                artwork_filter(table)
            ))),
            Registry => {
                let mut query =
                    QueryBuilder::new(format!("DELETE FROM {table} WHERE entity_type = "));
                query.push_bind(target.entity()).push(" AND entity_id");
                Some(query)
            }
            Reset { .. }
            | Links(_)
            | Artwork(_)
            | Manual
            | FileData
            | Shared
            | UserState
            | Derived => None,
        }
    })
}
