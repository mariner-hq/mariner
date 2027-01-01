//! Shared response DTOs for library and item endpoints.
//! Distinct from domain structs so schema changes never break the API.

mod catalog;
mod identity;
mod jobs;
mod media;
mod ops;
mod page;
mod playback_grants;
mod sessions;
mod social;
mod theme;

pub use catalog::*;
pub use identity::*;
pub use jobs::*;
pub use media::*;
pub use ops::*;
pub use page::*;
pub use playback_grants::*;
pub use sessions::*;
pub use social::*;
pub use theme::*;
