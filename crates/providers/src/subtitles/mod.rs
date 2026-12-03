//! Subtitle providers — the second provider family beside metadata, mirroring
//! [`crate::providers`]. Core composes the gateway and owns the download use
//! case; this module only talks to the network.
//!
//! OpenSubtitles is manually validated against the live service on the happy
//! path, SubDL follows its published docs, and Podnapisi is unverified.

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
pub use types::{SubtitleCandidate, SubtitleQuery, opensubtitles_hash};
