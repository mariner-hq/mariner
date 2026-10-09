//! Subtitle provider implementations.

mod archive;
mod not_found;
mod opensubtitles;
mod podnapisi;
mod recording;
mod stub;
mod subdl;

pub use not_found::NotFoundSubtitleProvider;
pub use opensubtitles::OpenSubtitlesProvider;
pub use podnapisi::PodnapisiProvider;
pub use recording::RecordingSubtitleProvider;
pub use stub::StubSubtitleProvider;
pub use subdl::SubdlProvider;
