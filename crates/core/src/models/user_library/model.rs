//! Per-user library access link table (MAR-033: multi-user).
//!
//! Admins see all libraries; standard users only see libraries listed here.
//! Default-deny: new non-admin accounts have zero rows.

use crate::domain::{LibraryId, UserId};

/// A row in the `user_libraries` link table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserLibrary {
    pub user_id: UserId,
    pub library_id: LibraryId,
}
