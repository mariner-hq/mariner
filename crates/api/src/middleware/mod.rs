//! Middleware — extractors and layers between the HTTP layer and handlers;
//! handlers rely on these rather than inventing their own auth checks.

pub(crate) mod attachment;
pub mod auth;
pub mod forwarded;
pub mod metrics;
pub mod rate_limit;
#[cfg(feature = "telemetry")]
pub mod telemetry;

pub use auth::{AuthUser, OptionalAuthUser};
pub use forwarded::{ClientHost, ClientIp, ClientScheme, ForwardedHeadersLayer};
pub use rate_limit::{ClientIpExtractor, RateLimiter};

use crate::error::ApiError;
use mariner_core::ModelError;

/// Require that `auth` is an admin, returning 403 if not.
///
/// Shared by every admin-only route module (webhooks, libraries, users, …)
/// instead of each module re-implementing the check.
pub fn require_admin(auth: &AuthUser) -> Result<(), ApiError> {
    if !auth.is_admin() {
        return Err(ApiError::Model(ModelError::InsufficientPermissions));
    }
    Ok(())
}
