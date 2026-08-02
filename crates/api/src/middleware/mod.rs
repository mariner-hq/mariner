//! Middleware — extractors and layers that sit between the HTTP layer and
//! handlers (ADR-006: handlers never invent their own auth checks).

pub mod auth;
pub mod forwarded;

pub use auth::{AuthUser, OptionalAuthUser};
pub use forwarded::{ClientHost, ClientIp, ClientScheme, ForwardedHeadersLayer};
