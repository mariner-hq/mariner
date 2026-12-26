//! Provider implementations for the gateway, one per file. Each implements one
//! of the traits in [`crate::traits`].

mod itunes;
mod musicbrainz;
mod not_found;
mod stub;
mod tmdb;
mod tvdb;
mod tvmaze;
mod wikipedia;

pub use itunes::ItunesProvider;
pub use musicbrainz::MusicBrainzProvider;
pub use not_found::NotFoundProvider;
pub use stub::StubProvider;
pub use tmdb::TmdbProvider;
pub use tvdb::TvdbProvider;
pub use tvmaze::TvmazeProvider;
pub use wikipedia::WikipediaEnricher;

use crate::{MatchProvider, ProviderError, ProviderPacerRegistry};
use std::sync::Arc;

/// A scan can omit a failed supplement. A replacement would delete the
/// previous value, so only a successful empty response means absence.
fn supplement<T>(
    result: Result<T, ProviderError>,
    replacement: bool,
) -> Result<Option<T>, ProviderError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if replacement => Err(error),
        Err(_) => Ok(None),
    }
}

fn verify_response_id(
    request: &str,
    returned: Option<i64>,
    replacement: bool,
) -> Result<(), ProviderError> {
    if replacement && !returned.is_some_and(|id| id > 0 && request.parse::<i64>() == Ok(id)) {
        return Err(ProviderError::ProviderFailure(
            "missing or mismatched response id".into(),
        ));
    }
    Ok(())
}

/// Build only keyless matches requested by an enabled library pipeline.
pub fn keyless_match_provider(
    name: &str,
    pacers: &ProviderPacerRegistry,
) -> Result<Option<Arc<dyn MatchProvider>>, ProviderError> {
    Ok(match name {
        "tvmaze" => Some(Arc::new(TvmazeProvider::new(pacers)?)),
        "musicbrainz" => Some(Arc::new(MusicBrainzProvider::new(pacers)?)),
        "itunes" => Some(Arc::new(ItunesProvider::new()?)),
        _ => None,
    })
}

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
