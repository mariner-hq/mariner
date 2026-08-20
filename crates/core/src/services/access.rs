//! Library-access authorization — the MAR-033 default-deny grants model.
//!
//! Standard users may only see and stream content in libraries they are
//! explicitly granted (`user_libraries`); admins bypass the grant check.
//! Every content read/stream surface consults [`can_access_library`] so the
//! grants table is enforced server-side — the frontend is never the
//! authorization boundary (ADR-061).
//!
//! Guest share-token flows are a separate authorization path: they scope via
//! the token's `ShareScope` and pass `None` for the viewer, skipping this
//! check — never via a privileged viewer flag.

use crate::domain::{LibraryId, UserId};
use crate::models::user_library;
use crate::services::ServiceError;
use sqlx::SqlitePool;
use std::collections::HashSet;

/// Whether `user_id` may access `library_id`. Admins always may; standard
/// users need an explicit grant in `user_libraries`. An indexed point lookup
/// (never the user's whole grant set — this runs on the HLS serving path).
pub async fn can_access_library(
    pool: &SqlitePool,
    is_admin: bool,
    user_id: &UserId,
    library_id: &LibraryId,
) -> Result<bool, ServiceError> {
    if is_admin {
        return Ok(true);
    }
    Ok(user_library::exists(pool, user_id.clone(), library_id.clone()).await?)
}

/// The set of libraries `user_id` is explicitly granted access to.
///
/// Callers that know the caller is an admin should skip this and pass an
/// unrestricted filter instead (admins see every library).
pub async fn granted_library_ids(
    pool: &SqlitePool,
    user_id: &UserId,
) -> Result<HashSet<LibraryId>, ServiceError> {
    let ids = user_library::find_for_user(pool, user_id.clone()).await?;
    Ok(ids.into_iter().collect())
}
