//! Subtitle provider implementations.

mod archive;
mod body;
#[cfg(any(test, feature = "test-utils"))]
mod not_found;
mod opensubtitles;
mod podnapisi;
#[cfg(any(test, feature = "test-utils"))]
mod recording;
#[cfg(any(test, feature = "test-utils"))]
mod stub;
mod subdl;

#[cfg(any(test, feature = "test-utils"))]
pub use not_found::NotFoundSubtitleProvider;
pub use opensubtitles::OpenSubtitlesProvider;
pub use podnapisi::PodnapisiProvider;
#[cfg(any(test, feature = "test-utils"))]
pub use recording::RecordingSubtitleProvider;
#[cfg(any(test, feature = "test-utils"))]
pub use stub::StubSubtitleProvider;
pub use subdl::SubdlProvider;
