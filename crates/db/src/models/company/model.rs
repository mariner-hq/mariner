//! Companies taxonomy and media-item-to-company join operations.
//!
//! Companies attach at the `media_item_id` level for movies and TV, like genres.
//! Identity lives in the `provider_ids` registry, so two companies may share a
//! name (hence no UNIQUE on `name`).

use crate::{CompanyId, ItemId, MediaItemCompanyId};

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Company {
    pub id: CompanyId,
    pub name: String,
    pub provider_id: Option<String>,
    pub slug: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewCompany {
    pub name: String,
    pub provider_id: Option<String>,
    pub slug: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemCompany {
    pub id: MediaItemCompanyId,
    pub media_item_id: ItemId,
    pub company_id: CompanyId,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewMediaItemCompany {
    pub media_item_id: ItemId,
    pub company_id: CompanyId,
    pub created_at: i64,
}
