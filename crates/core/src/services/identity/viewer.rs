//! Viewer context — who a content read is performed for: the account, the
//! parental content ceiling, and the granted-library scope. Bundling them keeps
//! read-path signatures cohesive; repositories still get the two filters apart.

use crate::parental::ContentRestriction;
use crate::{LibraryId, UserId};

/// The viewer a content read is evaluated against.
///
/// `allowed_libraries` is `None` for an admin and `Some` for a standard account;
/// an empty `Some` is valid (a fresh account), not an error. `is_admin` is
/// explicit so owner-scoped resources need not infer it from an empty grant set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    /// The authenticated account; `None` for a guest share token.
    pub user_id: Option<UserId>,
    pub is_admin: bool,
    /// Parental content ceiling; `None` never restricts.
    pub restriction: Option<ContentRestriction>,
    pub allowed_libraries: Option<Vec<LibraryId>>,
}

impl Viewer {
    /// An admin viewer: unrestricted by grants and never parentally restricted.
    pub fn admin(user_id: UserId) -> Self {
        Self {
            user_id: Some(user_id),
            is_admin: true,
            restriction: None,
            allowed_libraries: None,
        }
    }

    /// A standard account, scoped to its explicit grants.
    pub fn standard(
        user_id: UserId,
        restriction: Option<ContentRestriction>,
        allowed_libraries: Vec<LibraryId>,
    ) -> Self {
        Self {
            user_id: Some(user_id),
            is_admin: false,
            restriction,
            allowed_libraries: Some(allowed_libraries),
        }
    }

    /// A guest share-token viewer: no account, scoped to the single library the
    /// token grants. Never unrestricted, so forgetting the scope cannot leak every
    /// library the way an unrestricted default would.
    pub fn guest(shared_library: LibraryId) -> Self {
        Self {
            user_id: None,
            is_admin: false,
            restriction: None,
            allowed_libraries: Some(vec![shared_library]),
        }
    }

    pub fn restriction(&self) -> Option<&ContentRestriction> {
        self.restriction.as_ref()
    }

    pub fn allowed_libraries(&self) -> Option<&[LibraryId]> {
        self.allowed_libraries.as_deref()
    }
}
