//! Per-user library access link table: admins see all libraries, standard users
//! only those listed here, and new non-admin accounts start with zero rows.

use crate::{LibraryId, UserId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserLibrary {
    pub user_id: UserId,
    pub library_id: LibraryId,
}
