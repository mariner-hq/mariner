//! Cast & crew data model — people, cast roles, and crew credits.
//!
//! People are stored in a flat `people` table. Two join tables —
//! `media_item_cast` (acting roles with character_name + billing_order) and
//! `media_item_crew` (production roles with job title) — link people to media
//! items. Both use the same `media_item_id`-level convention as genres.

use crate::domain::{ItemId, MediaItemCastId, MediaItemCrewId, PersonId};
use crate::models::browse_query::SortDirection;

/// A person — actor, director, writer, etc.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Person {
    pub id: PersonId,
    pub name: String,
    pub provider_id: Option<String>,
    pub headshot_url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new person row.
#[derive(Debug, Clone)]
pub struct NewPerson {
    pub name: String,
    pub provider_id: Option<String>,
    pub headshot_url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A join-row linking a media item to an actor via a cast role.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemCast {
    pub id: MediaItemCastId,
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub character_name: Option<String>,
    pub billing_order: Option<i64>,
    pub created_at: i64,
}

/// Fields needed to credit a person as cast on a media item.
#[derive(Debug, Clone)]
pub struct NewMediaItemCast {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub character_name: Option<String>,
    pub billing_order: Option<i64>,
    pub created_at: i64,
}

/// A join-row linking a media item to a crew member.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemCrew {
    pub id: MediaItemCrewId,
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub job: String,
    pub created_at: i64,
}

/// Fields needed to credit a person as crew on a media item.
#[derive(Debug, Clone)]
pub struct NewMediaItemCrew {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub job: String,
    pub created_at: i64,
}

/// Parameters for removing a cast credit.
#[derive(Debug, Clone)]
pub struct UncreditCastParams<'a> {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub character_name: Option<&'a str>,
}

/// Parameters for removing a crew credit.
#[derive(Debug, Clone)]
pub struct UncreditCrewParams<'a> {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub job: &'a str,
}

/// A cast row joined with the person's name for embedding in item responses.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CastWithPerson {
    pub id: MediaItemCastId,
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub name: String,
    pub headshot_url: Option<String>,
    pub character_name: Option<String>,
    pub billing_order: Option<i64>,
    pub created_at: i64,
}

/// A crew row joined with the person's name for embedding in item responses.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CrewWithPerson {
    pub id: MediaItemCrewId,
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub name: String,
    pub headshot_url: Option<String>,
    pub job: String,
    pub created_at: i64,
}

/// A cast member aggregated across a show's or season's episodes — deduped by
/// person and ordered by episode-appearance count (the rollup's "star" signal;
/// per-episode billing order cannot survive aggregation). Read-only
/// presentation: no show-level cast tables exist (ADR-067 deferral), so the
/// show/season detail rolls the episode credits up.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AggregatedCast {
    pub person_id: PersonId,
    pub name: String,
    pub headshot_url: Option<String>,
    /// Distinct character names across the credited episodes, comma-joined
    /// (NULL when no episode carries a character name).
    pub characters: Option<String>,
    /// Number of episodes this person is credited on.
    pub appearances: i64,
}

/// A crew credit aggregated across a show's or season's episodes — deduped by
/// (person, job) so a director credited on five episodes is one row, while
/// distinct jobs stay separate, and ordered by episode-appearance count.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AggregatedCrew {
    pub person_id: PersonId,
    pub name: String,
    pub headshot_url: Option<String>,
    pub job: String,
    /// Number of episodes this person holds this job on.
    pub appearances: i64,
}

/// Browse order for the people listing. Distinct-title credit counts are the
/// default (most-credited first); recency reads the newest credit row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PersonSort {
    /// Most credited first, then name.
    #[default]
    CreditsDesc,
    /// Least credited first, then name.
    CreditsAsc,
    /// Name ascending.
    NameAsc,
    /// Name descending.
    NameDesc,
    /// Most recently credited first (NULLs last), then name.
    RecentlyCreditedDesc,
}

impl PersonSort {
    /// Parse the API's `sort` + `direction` query pair.
    ///
    /// `sort` is a direction-less token (`credits`, `name`, `recent`); the
    /// default direction depends on the field — credits default to descending
    /// (most credited first), name defaults to ascending (A–Z). `recent` has
    /// no meaningful ascending form. Returns `None` for an unknown token.
    pub fn parse(sort: Option<&str>, direction: Option<&str>) -> Option<Self> {
        // An unrecognized direction is a bad request, not a silent default:
        // the sort control would otherwise show an arrow the data contradicts.
        let direction = match direction {
            None => None,
            Some("asc") => Some(SortDirection::Asc),
            Some("desc") => Some(SortDirection::Desc),
            Some(_) => return None,
        };
        match (sort.unwrap_or("credits"), direction) {
            ("credits", Some(SortDirection::Asc)) => Some(PersonSort::CreditsAsc),
            ("credits", _) => Some(PersonSort::CreditsDesc),
            ("name", Some(SortDirection::Desc)) => Some(PersonSort::NameDesc),
            ("name", _) => Some(PersonSort::NameAsc),
            // Recency is one-directional: the newest credit is the only
            // meaningful order, so an explicit direction is rejected rather
            // than silently ignored.
            ("recent", None) => Some(PersonSort::RecentlyCreditedDesc),
            _ => None,
        }
    }
}
