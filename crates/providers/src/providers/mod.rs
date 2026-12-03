//! Provider implementations for the gateway, one per file. Each implements one
//! of the traits in [`crate::traits`].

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

/// Form-urlencode a string for a query parameter: spaces become `+`, unreserved
/// characters pass through, everything else is `%XX`.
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
