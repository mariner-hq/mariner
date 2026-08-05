//! Cast & crew data model — people, cast roles, and crew credits (MAR-020).
//!
//! People are stored in a flat `people` table. Two join tables —
//! `media_item_cast` (acting roles with character_name + billing_order) and
//! `media_item_crew` (production roles with job title) — link people to media
//! items. Both use the same `media_item_id`-level convention as genres
//! (MAR-019).

use crate::domain::{ItemId, MediaItemCastId, MediaItemCrewId, PersonId};

// ---------------------------------------------------------------------------
// People
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Media item cast (acting roles)
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Media item crew (production roles)
// ---------------------------------------------------------------------------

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
