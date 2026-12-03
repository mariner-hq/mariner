//! Cast & crew data model: a flat `people` table plus `media_item_cast`
//! (character + billing order) and `media_item_crew` (job) join tables, both
//! attached at the media-item level like genres.

use crate::models::browse_query::SortDirection;
use crate::{ItemId, MediaItemCastId, MediaItemCrewId, PersonId};

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Person {
    pub id: PersonId,
    pub name: String,
    pub provider_id: Option<String>,
    pub headshot_url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewPerson {
    pub name: String,
    pub provider_id: Option<String>,
    pub headshot_url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemCast {
    pub id: MediaItemCastId,
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub character_name: Option<String>,
    pub billing_order: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewMediaItemCast {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub character_name: Option<String>,
    pub billing_order: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemCrew {
    pub id: MediaItemCrewId,
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub job: String,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewMediaItemCrew {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub job: String,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct UncreditCastParams<'a> {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub character_name: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct UncreditCrewParams<'a> {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub job: &'a str,
}

/// A cast row joined with the person's name, for embedding in item responses.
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

/// A crew row joined with the person's name, for embedding in item responses.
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

/// A cast member rolled up across a show's or season's episodes: deduped by
/// person and ordered by episode count. This is a read-only presentation — no
/// show-level cast tables exist, so the detail pages roll episode credits up.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AggregatedCast {
    pub person_id: PersonId,
    pub name: String,
    pub headshot_url: Option<String>,
    /// Distinct character names across the credited episodes, comma-joined
    /// (NULL when no episode carries a character name).
    pub characters: Option<String>,
    pub appearances: i64,
}

/// A crew credit rolled up across episodes: deduped by (person, job) so a
/// director credited on five episodes is one row, ordered by episode count.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AggregatedCrew {
    pub person_id: PersonId,
    pub name: String,
    pub headshot_url: Option<String>,
    pub job: String,
    pub appearances: i64,
}

/// Browse order for the people listing, defaulting to most-credited first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PersonSort {
    #[default]
    CreditsDesc,
    CreditsAsc,
    NameAsc,
    NameDesc,
    /// Most recently credited first, never-credited last.
    RecentlyCreditedDesc,
}

impl PersonSort {
    /// Parse the API's `sort` + `direction` query pair.
    ///
    /// `sort` is a direction-less token (`credits`, `name`, `recent`); a
    /// missing direction takes the field's natural one (`credits` desc,
    /// `name` asc). An unknown token, or any direction on `recent`, is `None`.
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
            // Recency is one-directional, so an explicit direction is rejected
            // rather than silently ignored.
            ("recent", None) => Some(PersonSort::RecentlyCreditedDesc),
            _ => None,
        }
    }
}
