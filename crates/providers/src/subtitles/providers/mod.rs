//! Subtitle provider implementations.

mod not_found;
mod opensubtitles;
mod stub;

pub use not_found::NotFoundSubtitleProvider;
pub use opensubtitles::OpenSubtitlesProvider;
pub use stub::StubSubtitleProvider;
