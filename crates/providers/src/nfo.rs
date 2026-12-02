//! NFO sidecar file import and export.
//!
//! NFO files are XML sidecar files that live next to a media file on disk,
//! used by various media center applications to persist metadata. This module
//! provides two free functions — [`import`] and [`export`] — that convert
//! between NFO XML and the shared [`ProviderMetadata`] type.
//!
//! # Design notes
//!
//! * This is **not** a [`MetadataProvider`] implementation — the provider
//!   trait's search/fetch-by-id shape does not fit the "read the file that's
//!   already sitting there" use case.
//! * Only the **movie** NFO schema (`<movie>` root element) is supported
//!   here. TV-episode NFO (`<episodedetails>`) support is deferred to a
//!   follow-up — when adding it, do not silently merge shapes.
//! * Export is deliberately a standalone function callable on demand.
//!   It is **not** wired into the scanner or any automatic trigger — export
//!   writes files into the user's media library, which is a
//!   human-in-the-loop action. It must stay unwired until a production caller
//!   implements the library-write contract: an explicit default-off opt-in, a
//!   canonicalized target, containment to the item's own directory under the
//!   canonical library root, and a test for each. `scripts/adr/guards/adr-105.sh`
//!   fails the build if a caller appears first.
//! * [`export`] requires the caller to supply the target path. The helper
//!   [`nfo_path_for`] derives the deterministic path (`same_dir/same_stem.nfo`)
//!   from a media item's path — use it rather than constructing paths manually
//!   or, worse, trusting any path found inside parsed NFO content.
//! * [`import`] uses synchronous `std::fs::read_to_string`. Callers in an async
//!   context (e.g. HTTP handlers) must wrap it in `tokio::task::spawn_blocking`.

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

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors that can occur when importing or exporting NFO files.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NfoError {
    /// The NFO file is malformed XML or does not follow the expected schema.
    #[error("malformed NFO XML: {0}")]
    MalformedXml(String),

    /// The NFO file is valid XML but is missing a required field (e.g. `<title>`).
    #[error("missing required field in NFO: {0}")]
    MissingField(String),

    /// A file I/O operation failed (read, write, or create).
    #[error("NFO I/O error: {0}")]
    IoError(String),

    /// The root element is not a supported NFO type (only `<movie>` is supported).
    #[error("unsupported NFO type: {0}")]
    UnsupportedType(String),
}

// ---------------------------------------------------------------------------
// Internal XML model — movie schema
// ---------------------------------------------------------------------------

/// Represents a movie NFO file's content.
///
/// Root element: `<movie>`. Fields map directly to standard element names.
/// All fields except `title` are optional — a file with only a title is valid.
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
    /// Landscape artwork (Kodi `<fanart>` element, e.g. a 16:9 backdrop URL).
    /// Source: <https://kodi.wiki/view/NFO_files/Movies>
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fanart: Option<String>,
    /// Content rating (Kodi `<mpaa>` element, e.g. "PG-13").
    /// Source: <https://kodi.wiki/view/NFO_files/Movies>
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mpaa: Option<String>,
}

impl MovieNfo {
    /// Validate that all required fields are present.
    ///
    /// Currently the only required field is `title`. Returns
    /// [`NfoError::MissingField`] if any required field is absent.
    fn validate(&self) -> Result<(), NfoError> {
        if self.title.as_deref().is_none_or(|s| s.trim().is_empty()) {
            return Err(NfoError::MissingField("<title>".to_string()));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Root-element detection
// ---------------------------------------------------------------------------

/// Supported root element name.
const SUPPORTED_ROOT: &str = "movie";

/// Peek at the root element of an XML document and verify it is a supported
/// NFO type.
///
/// This inexpensive check runs before full deserialization so callers get
/// [`NfoError::UnsupportedType`] for a well-formed NFO file of an
/// unsupported type (e.g. a TV `<episodedetails>` file), rather than a
/// misleading [`NfoError::MalformedXml`] from a tag-name mismatch during
/// deserialization.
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

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Derive the NFO file path from a media item's path.
///
/// The NFO file is placed in the same directory as the media file, with the
/// same base name and the `.nfo` extension. This is deterministic and does
/// **not** depend on any metadata content, making it safe against path
/// injection through NFO file content.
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
    let parent = media_path.parent().unwrap_or(Path::new("."));
    let stem = media_path.file_stem().unwrap_or_default();
    parent.join(stem).with_extension("nfo")
}

/// Import metadata from an NFO file on disk.
///
/// Reads the XML file at `nfo_path`, parses it as a movie NFO, and returns
/// the equivalent [`ProviderMetadata`] struct.
///
/// # Errors
///
/// Returns [`NfoError::IoError`] if the file cannot be read.
/// Returns [`NfoError::UnsupportedType`] if the root element is not `<movie>`.
/// Returns [`NfoError::MalformedXml`] if the content is not valid XML or
/// does not match the expected schema.
/// Returns [`NfoError::MissingField`] if a required field (e.g. `<title>`)
/// is absent or empty.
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

    // Detect the root element before full deserialization so we can
    // distinguish unsupported NFO type from genuinely malformed XML.
    detect_root_element(&content)?;

    let movie: MovieNfo =
        from_str(&content).map_err(|e| NfoError::MalformedXml(format!("{:?}: {e}", nfo_path)))?;

    movie.validate()?;

    Ok(movie_nfo_to_provider_metadata(&movie))
}

/// Export metadata to an NFO file on disk.
///
/// Given a target file path and [`ProviderMetadata`], writes a valid movie
/// NFO XML file. The caller is responsible for providing the correct path
/// — use [`nfo_path_for`] to derive it deterministically from a media
/// item's path.
///
/// **Not wired into production.** Library roots are read-only by default.
/// Any production caller must gate this behind an explicit, default-off
/// opt-in, canonicalize both the library root and the target, and refuse any
/// target that is not a direct child of the canonical root and of the item's
/// own directory before calling `export`. Until that caller and its tests
/// exist, `scripts/adr/guards/adr-105.sh` keeps this function unwired.
///
/// # Errors
///
/// Returns [`NfoError::IoError`] if the file cannot be written (e.g. parent
/// directory does not exist or permission denied).
/// Returns [`NfoError::MalformedXml`] if the metadata cannot be serialized
/// to XML (this is extremely rare with the current schema).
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

// ---------------------------------------------------------------------------
// Internal conversions
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    // -- Fixture helpers ---------------------------------------------------

    /// A well-formed movie NFO for Example Title.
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

    /// A minimal NFO with only a title.
    const MINIMAL_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <title>The Minimal Movie</title>
</movie>
"#;

    /// Malformed XML (unclosed tag).
    const MALFORMED_NFO: &str = r#"<?xml version="1.0"?>
<movie>
    <title>Broken
</movie>"#;

    /// Well-formed XML but missing the required `<title>` element.
    const MISSING_TITLE_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <year>2020</year>
</movie>
"#;

    /// Well-formed XML but empty `<title>` element.
    const EMPTY_TITLE_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <title></title>
</movie>
"#;

    /// XML with leading whitespace before the root element — the peek
    /// loop must skip past whitespace/text events to find the Start event.
    const WHITESPACE_BEFORE_ROOT_NFO: &str = r#"
<movie>
    <title>Minimal</title>
</movie>
"#;

    /// XML with a comment before the root element — the peek loop must
    /// skip past Comment events to find the Start event.
    const COMMENT_BEFORE_ROOT_NFO: &str = r#"<!-- this is a comment -->
<movie>
    <title>Minimal</title>
</movie>
"#;

    /// Well-formed XML with an unsupported root element (TV episode NFO).
    const EPISODE_DETAILS_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<episodedetails>
    <title>Pilot</title>
    <season>1</season>
    <episode>1</episode>
    <plot>The first episode.</plot>
</episodedetails>
"#;

    /// Well-formed XML with an unknown root element.
    const UNKNOWN_ROOT_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<musicvideo>
    <title>Thriller</title>
</musicvideo>
"#;

    // -- import tests ------------------------------------------------------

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
        // A real TV-episode NFO (<episodedetails>) must NOT be misclassified
        // as MalformedXml — it's valid XML, just an unsupported NFO type.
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

    // -- export tests ------------------------------------------------------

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
        // The export path is supplied by the caller; the point is that
        // nfo_path_for does not consult the metadata at all. Confirm
        // that nfo_path_for uses the media path alone.
        let media_path = Path::new("/some/library/Example Title (2009).mkv");
        let derived = nfo_path_for(media_path);
        assert_eq!(derived, Path::new("/some/library/Example Title (2009).nfo"));

        // Even if we export metadata with a different title, the path
        // used must be the one derived from the media path, never from
        // the metadata title.
        let dir = tempfile::tempdir().expect("temp dir");
        let media_path = dir.path().join("Example Title (2009).mkv");
        // Just create the parent — we're testing that export writes to
        // the given path regardless of what's in the metadata.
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

        // Verify the NFO was written at the path derived from the media file
        assert!(
            nfo_path.exists(),
            "NFO file should exist at media-derived path"
        );
        let imported = import(&nfo_path).expect("import should succeed");
        // The metadata inside the NFO should contain our exported title
        assert_eq!(imported.title, "Totally Different Title");
        // But the file path itself is the media-derived path, not
        // "Totally Different Title.nfo"
        assert_eq!(nfo_path.file_stem().unwrap(), "Example Title (2009)");
    }

    // -- nfo_path_for tests -----------------------------------------------

    #[test]
    fn nfo_path_for_replaces_extension() {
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

    // -- Helpers -----------------------------------------------------------

    /// Write an NFO fixture to a temporary file and return its path
    /// along with the TempDir handle (so the directory stays alive
    /// for the caller's test assertions).
    fn write_temp_nfo(label: &str, content: &str) -> (PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(format!("{label}.nfo"));
        fs::write(&path, content).expect("write fixture");
        (path, dir)
    }
}
