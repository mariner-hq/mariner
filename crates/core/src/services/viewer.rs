//! Viewer context — who a content read is performed for.
//!
//! Every listing and detail query enforces the same axes: the account whose
//! user-state is stamped, the parental content ceiling, and the granted-library
//! scope. Bundling them keeps read-path signatures cohesive instead of growing
//! a parameter per axis (ADR-020). Repository calls still receive the two
//! query-layer filters separately — this is the service-layer shape.

use crate::domain::{LibraryId, UserId};
use crate::parental::ContentRestriction;

/// The viewer a content read is evaluated against.
///
/// `allowed_libraries` is `None` for an admin (unrestricted) and `Some` for a
/// standard account — an empty `Some` means no library is visible, which is a
/// valid state for a fresh account, not an error. `is_admin` is explicit so
/// owner-scoped resources (smart playlists) can distinguish an admin from a
/// guest without inferring it from an empty grant set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    /// The authenticated account; `None` for a guest share token.
    pub user_id: Option<UserId>,
    /// Whether the account bypasses grants and ownership checks.
    pub is_admin: bool,
    /// Parental content ceiling; `None` never restricts.
    pub restriction: Option<ContentRestriction>,
    /// Granted libraries for a standard account; `None` is unrestricted.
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

    /// A guest share-token viewer: no account, scoped to the single library
    /// the token grants.
    ///
    /// The token *is* the grant set — a guest viewer is never unrestricted, so
    /// forgetting to apply the token's scope cannot turn into "sees every
    /// library" (which an unrestricted default would).
    pub fn guest(shared_library: LibraryId) -> Self {
        Self {
            user_id: None,
            is_admin: false,
            restriction: None,
            allowed_libraries: Some(vec![shared_library]),
        }
    }

    /// The parental ceiling, if any.
    pub fn restriction(&self) -> Option<&ContentRestriction> {
        self.restriction.as_ref()
    }

    /// The granted-library filter; `None` is unrestricted.
    pub fn allowed_libraries(&self) -> Option<&[LibraryId]> {
        self.allowed_libraries.as_deref()
    }
}
