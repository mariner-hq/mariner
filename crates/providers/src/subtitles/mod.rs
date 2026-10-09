//! Subtitle providers — the second provider family beside metadata.
//!
//! Mirrors [`crate::providers`]: one [`SubtitleProvider`] trait, a gateway
//! that walks the configured providers, plain data types, and a shared error
//! taxonomy. `mariner-core` composes the gateway and owns the download use
//! case; this crate only talks to the network.
//!
//! **Verification status:** the OpenSubtitles request/response shape is
//! implemented from the public v1 REST convention but has NOT been verified
//! against live official docs (see `docs/metadata-provider.md`, OpenSubtitles
//! entry). Tests exercise our request construction against a mock; the live
//! shape needs a human confirmation pass before release.

pub mod error;
pub mod gateway;
pub mod providers;
pub mod traits;
pub mod types;

pub use error::{SubtitleGatewayError, SubtitleProviderError};
pub use gateway::SubtitleGateway;
pub use providers::{
    NotFoundSubtitleProvider, OpenSubtitlesProvider, PodnapisiProvider, RecordingSubtitleProvider,
    StubSubtitleProvider, SubdlProvider,
};
pub use traits::SubtitleProvider;
pub use types::{opensubtitles_hash, SubtitleCandidate, SubtitleQuery};
