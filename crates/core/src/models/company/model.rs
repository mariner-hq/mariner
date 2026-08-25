//! Companies taxonomy and media-item-to-company join operations.
//!
//! Companies attach at the `media_item_id` level uniformly for both movies and
//! TV, mirroring the `genres` + `media_item_genres` pattern. Identity is
//! recorded in the `provider_ids` registry (entity_type='company'), so two
//! different companies may legitimately share a name (hence no UNIQUE
//! constraint on `companies.name`).

use crate::domain::{CompanyId, ItemId, MediaItemCompanyId};

/// A single company in the flat taxonomy.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Company {
    pub id: CompanyId,
    pub name: String,
    pub provider_id: Option<String>,
    pub slug: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new company row.
#[derive(Debug, Clone)]
pub struct NewCompany {
    pub name: String,
    pub provider_id: Option<String>,
    pub slug: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A join-row linking a media item to a company.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemCompany {
    pub id: MediaItemCompanyId,
    pub media_item_id: ItemId,
    pub company_id: CompanyId,
    pub created_at: i64,
}

/// Fields needed to tag a media item with a company.
#[derive(Debug, Clone)]
pub struct NewMediaItemCompany {
    pub media_item_id: ItemId,
    pub company_id: CompanyId,
    pub created_at: i64,
}
