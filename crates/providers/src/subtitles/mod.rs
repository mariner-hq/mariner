//! Subtitle providers — the second provider family beside metadata.
//!
//! Mirrors [`crate::providers`]: one [`SubtitleProvider`] trait, a gateway
//! that walks the configured providers, plain data types, and a shared error
//! taxonomy. `mariner-core` composes the gateway and owns the download use
//! case; this crate only talks to the network.
//!
//! **Verification status:** OpenSubtitles search/download/preview were manually
//! validated against the live service (happy path); SubDL follows its published
//! API docs; Podnapisi is unverified against the live service. See
//! `docs/features/subtitles.md` and `docs/metadata-provider.md`.

pub mod error;
pub mod gateway;
pub mod providers;
pub mod traits;
pub mod types;

pub use error::{SubtitleGatewayError, SubtitleProviderError};
pub use gateway::SubtitleGateway;
#[cfg(any(test, feature = "test-utils"))]
pub use providers::{NotFoundSubtitleProvider, RecordingSubtitleProvider, StubSubtitleProvider};
pub use providers::{OpenSubtitlesProvider, PodnapisiProvider, SubdlProvider};
pub use traits::SubtitleProvider;
pub use types::{opensubtitles_hash, SubtitleCandidate, SubtitleQuery};
