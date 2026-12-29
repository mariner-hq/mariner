//! NFO sidecar file import and export.
//!
//! NFO files are XML sidecars that media centre applications keep next to a
//! media file to persist metadata; [`import`] and [`export`] convert between
//! NFO XML and [`ProviderMetadata`]. Only the movie schema (`<movie>` root) is
//! supported — a TV `<episodedetails>` file is rejected as an unsupported type
//! rather than misparsed.
//!
//! [`export`] is deliberately not wired into the scanner: it writes into the
//! user's media library, so a production caller must first implement the
//! library-write contract (explicit default-off opt-in, canonicalized target
//! contained to the item's own directory under the canonical library root).
//! [`import`] reads synchronously, so async callers must wrap it in
//! `tokio::task::spawn_blocking`.

use std::fs;
use std::path::Path;
use std::path::PathBuf;

use quick_xml::Reader;
use quick_xml::de::from_str;
use quick_xml::events::Event;
use quick_xml::se::to_string;
use serde::Deserialize;
use serde::Serialize;
use thiserror::Error;

use crate::ProviderImage;
use crate::ProviderMediaType;
use crate::ProviderMetadata;

/// Errors that can occur when importing or exporting NFO files.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NfoError {
    #[error("malformed NFO XML: {0}")]
    MalformedXml(String),

    #[error("missing required field in NFO: {0}")]
    MissingField(String),

    #[error("NFO I/O error: {0}")]
    IoError(String),

    #[error("unsupported NFO type: {0}")]
    UnsupportedType(String),
}

/// Represents a movie NFO file's content (`<movie>` root). All fields except
/// `title` are optional — a file with only a title is valid.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename = "movie")]
struct MovieNfo {
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    year: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runtime: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    premiered: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rating: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    votes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    poster: Option<String>,
    /// Landscape artwork (Kodi `<fanart>` element, a 16:9 backdrop URL).
    /// Source: <https://kodi.wiki/view/NFO_files/Movies>
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fanart: Option<String>,
    /// Content rating (Kodi `<mpaa>` element, e.g. "PG-13").
    /// Source: <https://kodi.wiki/view/NFO_files/Movies>
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mpaa: Option<String>,
}

impl MovieNfo {
    /// Validate that all required fields are present (`title` is the only one).
    fn validate(&self) -> Result<(), NfoError> {
        if self.title.as_deref().is_none_or(|s| s.trim().is_empty()) {
            return Err(NfoError::MissingField("<title>".to_string()));
        }
        Ok(())
    }
}

/// Supported root element name.
const SUPPORTED_ROOT: &str = "movie";

/// Peek at the root element before full deserialization, so a well-formed NFO
/// of an unsupported type (e.g. a TV `<episodedetails>` file) yields
/// [`NfoError::UnsupportedType`] instead of a misleading `MalformedXml` from a
/// tag-name mismatch.
fn detect_root_element(xml: &str) -> Result<(), NfoError> {
    let mut reader = Reader::from_str(xml);

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let qn = e.name();
                let name = std::str::from_utf8(qn.as_ref()).unwrap_or("<non-utf8>");
                if name != SUPPORTED_ROOT {
                    return Err(NfoError::UnsupportedType(format!(
                        "expected root <{SUPPORTED_ROOT}>, found <{name}>"
                    )));
                }
                return Ok(());
            }
            Ok(Event::Eof) => {
                return Err(NfoError::MalformedXml("no root element found".to_string()));
            }
            Err(e) => {
                return Err(NfoError::MalformedXml(format!("XML parse error: {e}")));
            }
            _ => continue,
        }
    }
}

/// Derive the deterministic NFO path (`same_dir/same_stem.nfo`) from a media
/// item's path. It depends on nothing but the path — never on NFO content or
/// metadata — so it cannot be redirected by injected paths.
///
/// # Examples
///
/// ```
/// use mariner_providers::nfo_path_for;
/// use std::path::Path;
///
/// let nfo_path = nfo_path_for(Path::new("/media/movies/Example Title (2010).mkv"));
/// assert_eq!(nfo_path, Path::new("/media/movies/Example Title (2010).nfo"));
/// ```
pub fn nfo_path_for(media_path: &Path) -> PathBuf {
    media_path.with_extension("nfo")
}

/// Import metadata from an NFO file on disk, parsing it as a movie NFO.
///
/// # Errors
///
/// Returns the [`NfoError`] variant matching the failure: the file cannot be
/// read, its root is not `<movie>`, the XML is malformed, or `<title>` is
/// missing or empty.
///
/// # Example
///
/// ```no_run
/// use mariner_providers::import;
/// use std::path::Path;
///
/// let metadata = import(Path::new("/media/movies/Example Title (2010).nfo")).unwrap();
/// assert_eq!(metadata.title, "Example Title");
/// ```
pub fn import(nfo_path: &Path) -> Result<ProviderMetadata, NfoError> {
    let content = fs::read_to_string(nfo_path)
        .map_err(|e| NfoError::IoError(format!("cannot read {:?}: {e}", nfo_path)))?;

    // Distinguish an unsupported NFO type from genuinely malformed XML.
    detect_root_element(&content)?;

    let movie: MovieNfo =
        from_str(&content).map_err(|e| NfoError::MalformedXml(format!("{:?}: {e}", nfo_path)))?;

    movie.validate()?;

    Ok(movie_nfo_to_provider_metadata(&movie))
}

/// Export metadata to an NFO file on disk, writing valid movie NFO XML.
///
/// The caller supplies the target path — use [`nfo_path_for`] rather than
/// constructing one. This is not wired into production: library roots are
/// read-only by default, and any caller must gate it behind an explicit
/// default-off opt-in and refuse a target outside the item's own directory
/// under the canonical library root.
///
/// # Errors
///
/// Returns [`NfoError::IoError`] if the file cannot be written, or
/// [`NfoError::MalformedXml`] if serialization fails (extremely rare with the
/// current schema).
///
/// # Example
///
/// ```no_run
/// use mariner_providers::{export, nfo_path_for};
/// use mariner_providers::{ProviderMediaType, ProviderMetadata};
/// use std::path::Path;
///
/// let metadata = ProviderMetadata {
///     provider_id: String::new(),
///     title: "Example Title".to_string(),
///     year: Some(2010),
///     media_type: ProviderMediaType::Movie,
///     runtime: None,
///     overview: None,
///     poster_url: None,
///     provider: "nfo".to_string(),
///     release_date: None,
///     vote_average: None,
///     vote_count: None,
///     content_rating: None,
///     genres: vec![],
///     cast: vec![],
///     crew: vec![],
///     seasons: vec![],
///     artist_credits: vec![],
///   ..Default::default()
/// };
/// let nfo_path = nfo_path_for(Path::new("/media/movies/Example Title (2010).mkv"));
/// export(&nfo_path, &metadata).unwrap();
/// ```
pub fn export(nfo_path: &Path, metadata: &ProviderMetadata) -> Result<(), NfoError> {
    let movie = provider_metadata_to_movie_nfo(metadata);

    let xml_body = to_string(&movie)
        .map_err(|e| NfoError::MalformedXml(format!("serialization failed: {e}")))?;

    let xml =
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{xml_body}\n");

    fs::write(nfo_path, &xml)
        .map_err(|e| NfoError::IoError(format!("cannot write {:?}: {e}", nfo_path)))?;

    Ok(())
}

fn movie_nfo_to_provider_metadata(movie: &MovieNfo) -> ProviderMetadata {
    let mut images = Vec::with_capacity(2);
    if let Some(p) = movie.poster.as_deref() {
        images.push(ProviderImage::new(p, "poster"));
    }
    if let Some(f) = movie.fanart.as_deref() {
        images.push(ProviderImage::new(f, "backdrop"));
    }
    ProviderMetadata {
        provider_id: String::new(),
        title: movie.title.clone().unwrap_or_default(),
        year: movie.year.map(|y| y as i64),
        media_type: ProviderMediaType::Movie,
        runtime: movie.runtime.map(|r| r as i64),
        overview: movie.plot.clone(),
        poster_url: movie.poster.clone(),
        provider: "nfo".to_string(),
        release_date: movie.premiered.clone(),
        vote_average: movie.rating,
        vote_count: movie.votes.map(|v| v as i64),
        content_rating: movie.mpaa.clone(),
        genres: vec![],
        cast: vec![],
        crew: vec![],
        seasons: vec![],
        artist_credits: vec![],
        images,
        ..Default::default()
    }
}

fn provider_metadata_to_movie_nfo(meta: &ProviderMetadata) -> MovieNfo {
    MovieNfo {
        title: Some(meta.title.clone()),
        year: meta.year.map(|y| y as i32),
        plot: meta.overview.clone(),
        runtime: meta.runtime.map(|r| r as i32),
        premiered: meta.release_date.clone(),
        rating: meta.vote_average,
        votes: meta.vote_count.map(|v| v as i32),
        poster: meta.poster_url.clone(),
        // Round-trip the best backdrop variant, when one was harvested.
        fanart: meta
            .images
            .iter()
            .find(|i| i.image_type.as_deref() == Some("backdrop"))
            .map(|i| i.url.clone()),
        mpaa: meta.content_rating.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const EXAMPLE_TITLE_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <title>Example Title</title>
    <year>2010</year>
    <plot>A thief who steals corporate secrets through dream-sharing technology is given the task of planting an idea into the mind of a C.E.O.</plot>
    <runtime>148</runtime>
    <premiered>2010-07-16</premiered>
    <rating>8.8</rating>
    <votes>2433000</votes>
    <poster>https://example.com/example_title_poster.jpg</poster>
    <mpaa>PG-13</mpaa>
</movie>
"#;

    const MINIMAL_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <title>The Minimal Movie</title>
</movie>
"#;

    const MALFORMED_NFO: &str = r#"<?xml version="1.0"?>
<movie>
    <title>Broken
</movie>"#;

    const MISSING_TITLE_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <year>2020</year>
</movie>
"#;

    const EMPTY_TITLE_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <title></title>
</movie>
"#;

    /// The peek loop must skip whitespace/text events before the Start event.
    const WHITESPACE_BEFORE_ROOT_NFO: &str = r#"
<movie>
    <title>Minimal</title>
</movie>
"#;

    /// The peek loop must skip Comment events before the Start event.
    const COMMENT_BEFORE_ROOT_NFO: &str = r#"<!-- this is a comment -->
<movie>
    <title>Minimal</title>
</movie>
"#;

    const EPISODE_DETAILS_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<episodedetails>
    <title>Pilot</title>
    <season>1</season>
    <episode>1</episode>
    <plot>The first episode.</plot>
</episodedetails>
"#;

    const UNKNOWN_ROOT_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<musicvideo>
    <title>Thriller</title>
</musicvideo>
"#;

    #[test]
    fn import_parses_well_formed_nfo_into_provider_metadata() {
        let (nfo_path, _dir) = write_temp_nfo("import_well_formed", EXAMPLE_TITLE_NFO);
        let meta = import(&nfo_path).expect("import should succeed");

        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2010));
        assert_eq!(
            meta.overview.as_deref(),
            Some(
                "A thief who steals corporate secrets through dream-sharing technology is given the task of planting an idea into the mind of a C.E.O."
            )
        );
        assert_eq!(meta.runtime, Some(148));
        assert_eq!(meta.release_date.as_deref(), Some("2010-07-16"));
        assert_eq!(meta.vote_average, Some(8.8));
        assert_eq!(meta.vote_count, Some(2433000));
        assert_eq!(meta.content_rating.as_deref(), Some("PG-13"));
        assert_eq!(
            meta.poster_url.as_deref(),
            Some("https://example.com/example_title_poster.jpg")
        );
        assert_eq!(meta.provider, "nfo");
        assert_eq!(meta.media_type, ProviderMediaType::Movie);
    }

    #[test]
    fn import_handles_minimal_nfo_with_only_title() {
        let (nfo_path, _dir) = write_temp_nfo("import_minimal", MINIMAL_NFO);
        let meta = import(&nfo_path).expect("import should succeed");

        assert_eq!(meta.title, "The Minimal Movie");
        assert!(meta.year.is_none());
        assert!(meta.overview.is_none());
        assert!(meta.runtime.is_none());
    }

    #[test]
    fn import_malformed_xml_returns_malformed_xml_error() {
        let (nfo_path, _dir) = write_temp_nfo("import_malformed", MALFORMED_NFO);
        let err = import(&nfo_path).expect_err("import should fail");

        assert!(
            matches!(err, NfoError::MalformedXml(_)),
            "expected MalformedXml, got {err:?}"
        );
    }

    #[test]
    fn import_missing_title_returns_missing_field_error() {
        let (nfo_path, _dir) = write_temp_nfo("import_no_title", MISSING_TITLE_NFO);
        let err = import(&nfo_path).expect_err("import should fail");

        assert!(
            matches!(err, NfoError::MissingField(ref f) if f == "<title>"),
            "expected MissingField(<title>), got {err:?}"
        );
    }

    #[test]
    fn import_empty_title_returns_missing_field_error() {
        let (nfo_path, _dir) = write_temp_nfo("import_empty_title", EMPTY_TITLE_NFO);
        let err = import(&nfo_path).expect_err("import should fail");

        assert!(
            matches!(err, NfoError::MissingField(ref f) if f == "<title>"),
            "expected MissingField(<title>), got {err:?}"
        );
    }

    #[test]
    fn import_nonexistent_file_returns_io_error() {
        let nfo_path = Path::new("/tmp/does_not_exist_12345.nfo");
        let err = import(nfo_path).expect_err("import should fail");

        assert!(
            matches!(err, NfoError::IoError(_)),
            "expected IoError, got {err:?}"
        );
    }

    #[test]
    fn import_nfo_with_leading_whitespace_still_parses() {
        let (nfo_path, _dir) = write_temp_nfo("import_whitespace", WHITESPACE_BEFORE_ROOT_NFO);
        let meta = import(&nfo_path).expect("whitespace before root should be fine");
        assert_eq!(meta.title, "Minimal");
    }

    #[test]
    fn import_nfo_with_comment_before_root_still_parses() {
        let (nfo_path, _dir) = write_temp_nfo("import_comment", COMMENT_BEFORE_ROOT_NFO);
        let meta = import(&nfo_path).expect("comment before root should be fine");
        assert_eq!(meta.title, "Minimal");
    }

    #[test]
    fn import_unsupported_root_episodedetails_returns_unsupported_type_error() {
        // Valid XML of an unsupported NFO type must not be misclassified as
        // MalformedXml.
        let (nfo_path, _dir) = write_temp_nfo("import_episode", EPISODE_DETAILS_NFO);
        let err = import(&nfo_path).expect_err("import should fail");

        let msg = format!("{err:?}");
        assert!(
            matches!(err, NfoError::UnsupportedType(ref s) if s.contains("episodedetails")),
            "expected UnsupportedType mentioning 'episodedetails', got {msg}"
        );
    }

    #[test]
    fn import_unsupported_root_unknown_returns_unsupported_type_error() {
        let (nfo_path, _dir) = write_temp_nfo("import_unknown_root", UNKNOWN_ROOT_NFO);
        let err = import(&nfo_path).expect_err("import should fail");

        let msg = format!("{err:?}");
        assert!(
            matches!(err, NfoError::UnsupportedType(ref s) if s.contains("musicvideo")),
            "expected UnsupportedType mentioning 'musicvideo', got {msg}"
        );
    }

    #[test]
    fn export_round_trips_to_equivalent_data() {
        let dir = tempfile::tempdir().expect("temp dir");
        let nfo_path = dir.path().join("round_trip.nfo");

        let original = ProviderMetadata {
            provider_id: String::new(),
            title: "Example Title".to_string(),
            year: Some(1999),
            media_type: ProviderMediaType::Movie,
            runtime: Some(136),
            overview: Some(
                "A computer hacker learns about the true nature of reality.".to_string(),
            ),
            poster_url: Some("https://example.com/matrix_poster.jpg".to_string()),
            provider: "nfo".to_string(),
            release_date: Some("1999-03-31".to_string()),
            vote_average: Some(8.7),
            vote_count: Some(1950000),
            content_rating: Some("R".to_string()),
            genres: vec![],
            cast: vec![],
            crew: vec![],
            seasons: vec![],
            artist_credits: vec![],
            ..Default::default()
        };

        export(&nfo_path, &original).expect("export should succeed");

        let imported = import(&nfo_path).expect("import should succeed");

        assert_eq!(imported.title, original.title);
        assert_eq!(imported.year, original.year);
        assert_eq!(imported.runtime, original.runtime);
        assert_eq!(imported.overview, original.overview);
        assert_eq!(imported.poster_url, original.poster_url);
        assert_eq!(imported.release_date, original.release_date);
        assert_eq!(imported.vote_average, original.vote_average);
        assert_eq!(imported.vote_count, original.vote_count);
        assert_eq!(imported.content_rating, original.content_rating);
        assert_eq!(imported.media_type, ProviderMediaType::Movie);
    }

    #[test]
    fn export_writes_valid_xml() {
        let dir = tempfile::tempdir().expect("temp dir");
        let nfo_path = dir.path().join("valid_xml.nfo");

        let meta = ProviderMetadata {
            provider_id: String::new(),
            title: "Test".to_string(),
            year: None,
            media_type: ProviderMediaType::Movie,
            runtime: None,
            overview: None,
            poster_url: None,
            provider: "nfo".to_string(),
            release_date: None,
            vote_average: None,
            vote_count: None,
            content_rating: None,
            genres: vec![],
            cast: vec![],
            crew: vec![],
            seasons: vec![],
            artist_credits: vec![],
            ..Default::default()
        };

        export(&nfo_path, &meta).expect("export should succeed");

        let content = fs::read_to_string(&nfo_path).expect("should read back");
        assert!(content.starts_with("<?xml"), "should have XML declaration");
        assert!(
            content.contains("<movie>"),
            "should have movie root element"
        );
        assert!(
            content.contains("<title>Test</title>"),
            "should contain title"
        );
    }

    #[test]
    fn export_path_derived_from_media_path_not_metadata() {
        // `nfo_path_for` uses the media path alone — never the metadata.
        let media_path = Path::new("/some/library/Example Title (2009).mkv");
        let derived = nfo_path_for(media_path);
        assert_eq!(derived, Path::new("/some/library/Example Title (2009).nfo"));

        // Export writes to whatever path the caller supplied, whatever the title.
        let dir = tempfile::tempdir().expect("temp dir");
        let media_path = dir.path().join("Example Title (2009).mkv");
        let nfo_path = nfo_path_for(&media_path);

        let meta = ProviderMetadata {
            provider_id: String::new(),
            title: "Totally Different Title".to_string(),
            year: None,
            media_type: ProviderMediaType::Movie,
            runtime: None,
            overview: None,
            poster_url: None,
            provider: "nfo".to_string(),
            release_date: None,
            vote_average: None,
            vote_count: None,
            content_rating: None,
            genres: vec![],
            cast: vec![],
            crew: vec![],
            seasons: vec![],
            artist_credits: vec![],
            ..Default::default()
        };

        export(&nfo_path, &meta).expect("export should succeed");

        assert!(
            nfo_path.exists(),
            "NFO file should exist at media-derived path"
        );
        let imported = import(&nfo_path).expect("import should succeed");
        assert_eq!(imported.title, "Totally Different Title");
        // The file name comes from the media path, not the metadata title.
        assert_eq!(nfo_path.file_stem().unwrap(), "Example Title (2009)");
    }

    #[test]
    fn nfo_path_for_replaces_extension() {
        assert_eq!(
            nfo_path_for(Path::new("Office.S01E01.mkv")),
            Path::new("Office.S01E01.nfo")
        );
        let result = nfo_path_for(Path::new("/movies/test.mkv"));
        assert_eq!(result, Path::new("/movies/test.nfo"));
    }

    #[test]
    fn nfo_path_for_preserves_directory() {
        let result = nfo_path_for(Path::new("/a/b/c/movie.avi"));
        assert_eq!(result, Path::new("/a/b/c/movie.nfo"));
    }

    #[test]
    fn nfo_path_for_handles_no_parent() {
        let result = nfo_path_for(Path::new("movie.mp4"));
        assert_eq!(result, Path::new("movie.nfo"));
    }

    /// Write an NFO fixture to a temp file; the returned `TempDir` keeps the
    /// directory alive for the caller's assertions.
    fn write_temp_nfo(label: &str, content: &str) -> (PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(format!("{label}.nfo"));
        fs::write(&path, content).expect("write fixture");
        (path, dir)
    }
}
