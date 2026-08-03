//! Provider implementations for the gateway.
//!
//! Each provider in this directory implements one of the traits defined in
//! [`crate::metadata::traits`]: [`MatchProvider`], [`FieldEnricher`], or
//! [`ArtworkFetcher`].

mod itunes;
mod musicbrainz;
mod not_found;
mod stub;
mod tmdb;
mod tvdb;
mod wikipedia;

pub use itunes::ItunesProvider;
pub use musicbrainz::MusicBrainzProvider;
pub use not_found::NotFoundProvider;
pub use stub::StubProvider;
pub use tmdb::TmdbProvider;
pub use tvdb::TvdbProvider;
pub use wikipedia::WikipediaEnricher;

/// URL-encode a string for use in query parameters (form-urlencoded).
///
/// Spaces become `+`. Unreserved characters pass through. Everything else
/// is percent-encoded as `%XX`.
pub(crate) fn urlencoding(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                result.push(b as char);
            }
            b' ' => result.push('+'),
            _ => {
                result.push('%');
                result.push_str(&format!("{b:02X}"));
            }
        }
    }
    result
}
