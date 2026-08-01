//! Stub / test metadata provider — returns canned in-memory data.
//!
//! This provider is used to prove out the [`MetadataProvider`] trait without
//! any network calls. It also serves as a reference implementation for real
//! providers.

use async_trait::async_trait;

use crate::metadata::{
    MetadataProvider, ProviderError, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
};
use crate::models::LibraryType;

/// A stub metadata provider that returns fixed, in-memory data.
///
/// Known search queries:
/// - `"Example Title"` → one movie result
/// - `"Example Title"` → two results (movie + TV)
///
/// Known `provider_id` values:
/// - `"stub-movie-example_title"` → movie metadata for Example Title
/// - `"stub-movie-matrix"` → movie metadata for Example Title
/// - `"stub-tv-matrix"` → TV metadata for Example Title (animated series)
///
/// Anything else returns [`ProviderError::NotFound`].
pub struct StubProvider {
    /// Known full metadata records, keyed by `provider_id`.
    details: Vec<ProviderMetadata>,
}

impl StubProvider {
    /// Create a new `StubProvider` with the default canned data set.
    pub fn new() -> Self {
        Self {
            details: vec![
                ProviderMetadata {
                    provider_id: "stub-movie-example_title".into(),
                    title: "Example Title".into(),
                    year: Some(2010),
                    media_type: ProviderMediaType::Movie,
                    runtime: Some(148),
                    overview: Some(
                        "A thief who steals corporate secrets through dream-sharing \
                         technology is given the task of planting an idea."
                            .into(),
                    ),
                    poster_url: Some("https://example.com/posters/example_title.jpg".into()),
                    release_date: Some("2010-07-16".into()),
                    vote_average: Some(8.8),
                    vote_count: Some(2500000),
                    content_rating: Some("PG-13".into()),
                    provider: "stub".into(),
                },
                ProviderMetadata {
                    provider_id: "stub-movie-matrix".into(),
                    title: "Example Title".into(),
                    year: Some(1999),
                    media_type: ProviderMediaType::Movie,
                    runtime: Some(136),
                    overview: Some(
                        "A computer hacker learns about the true nature of his \
                         reality and his role in the war against its controllers."
                            .into(),
                    ),
                    poster_url: Some("https://example.com/posters/example_title.jpg".into()),
                    release_date: Some("1999-03-31".into()),
                    vote_average: Some(8.7),
                    vote_count: Some(2000000),
                    content_rating: Some("R".into()),
                    provider: "stub".into(),
                },
                ProviderMetadata {
                    provider_id: "stub-tv-matrix".into(),
                    title: "Example Title: The Animated Series".into(),
                    year: Some(2003),
                    media_type: ProviderMediaType::Tv,
                    runtime: Some(90),
                    overview: Some(
                        "A collection of animated short stories set in the \
                         universe of Example Title."
                            .into(),
                    ),
                    poster_url: Some("https://example.com/posters/matrix-anime.jpg".into()),
                    release_date: Some("2003-06-03".into()),
                    vote_average: Some(7.2),
                    vote_count: Some(85000),
                    // Deliberately no rating — exercises the None path.
                    content_rating: None,
                    provider: "stub".into(),
                },
            ],
        }
    }

    /// Filter known details by title (case-insensitive), returning a search
    /// result for each match.  Every result carries the record's own
    /// `media_type` — it does *not* echo the caller's search-scope hint.
    fn search_by_title(&self, query: &str) -> Vec<ProviderSearchResult> {
        let query_lower = query.to_lowercase();

        self.details
            .iter()
            .filter(|m| m.title.to_lowercase().contains(&query_lower))
            .map(|m| ProviderSearchResult {
                // Clone: `m` is a shared reference into `self.details` (Vec<ProviderMetadata>),
                // so we need owned String/ProviderMediaType values for the returned struct.
                provider_id: m.provider_id.clone(),
                title: m.title.clone(),
                year: m.year,
                media_type: m.media_type.clone(),
            })
            .collect()
    }

    /// Find a detail record by exact `provider_id` string.
    fn find_by_id(&self, provider_id: &str) -> Option<ProviderMetadata> {
        self.details
            .iter()
            .find(|m| m.provider_id == provider_id)
            // Clone: `m` is a shared reference; `cloned()` converts &ProviderMetadata
            // to an owned ProviderMetadata by cloning the inner Strings and scalars.
            .cloned()
    }
}

impl Default for StubProvider {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Trait implementation
// ---------------------------------------------------------------------------

#[async_trait]
impl MetadataProvider for StubProvider {
    async fn search(
        &self,
        query: &str,
        _media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        let results = self.search_by_title(query);

        if results.is_empty() {
            return Err(ProviderError::NotFound(query.to_string()));
        }

        Ok(results)
    }

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        self.find_by_id(provider_id)
            .ok_or_else(|| ProviderError::NotFound(provider_id.to_string()))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::ProviderMediaType;

    fn stub() -> StubProvider {
        StubProvider::new()
    }

    // -- search tests -------------------------------------------------------

    #[tokio::test]
    async fn stub_search_returns_canned_results_for_known_query() {
        let provider = stub();
        let results = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search should succeed for known query");

        assert_eq!(results.len(), 1, "should find exactly one result");
        let r = &results[0];
        assert_eq!(r.provider_id, "stub-movie-example_title");
        assert_eq!(r.title, "Example Title");
        assert_eq!(r.year, Some(2010));
        assert_eq!(r.media_type, ProviderMediaType::Movie);
    }

    #[tokio::test]
    async fn stub_search_returns_results_with_own_media_types_not_caller_hint() {
        let provider = stub();

        // Search "Example Title" with Movie as the hint — should still return both
        // a movie result and a TV result, each carrying its own actual type.
        let results = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 2, "should find two matrix-related items");

        // Sort by provider_id so assertions don't depend on iteration order.
        let mut sorted = results.clone();
        sorted.sort_by(|a, b| a.provider_id.cmp(&b.provider_id));

        assert_eq!(sorted[0].provider_id, "stub-movie-matrix");
        assert_eq!(sorted[0].media_type, ProviderMediaType::Movie);

        assert_eq!(sorted[1].provider_id, "stub-tv-matrix");
        assert_eq!(sorted[1].media_type, ProviderMediaType::Tv);
    }

    #[tokio::test]
    async fn stub_search_returns_error_for_unknown_query() {
        let provider = stub();
        let err = provider
            .search(
                "nonexistent-title-that-surely-does-not-exist",
                &LibraryType::Movie,
            )
            .await
            .expect_err("search should fail for unknown query");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg.contains("nonexistent")),
            "expected NotFound, got {err:?}"
        );
    }

    // -- fetch_details tests ------------------------------------------------

    #[tokio::test]
    async fn stub_fetch_details_returns_canned_metadata_for_known_id() {
        let provider = stub();
        let meta = provider
            .fetch_details("stub-movie-example_title")
            .await
            .expect("fetch_details should succeed for known ID");

        assert_eq!(meta.provider_id, "stub-movie-example_title");
        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2010));
        assert_eq!(meta.media_type, ProviderMediaType::Movie);
        assert_eq!(meta.runtime, Some(148));
        assert!(meta.overview.as_ref().unwrap().contains("dream"));
        assert_eq!(meta.release_date.as_deref(), Some("2010-07-16"));
        assert!((meta.vote_average.unwrap() - 8.8).abs() < 0.01);
        assert_eq!(meta.vote_count, Some(2500000));
        assert_eq!(meta.content_rating.as_deref(), Some("PG-13"));
        assert_eq!(meta.provider, "stub");
    }

    #[tokio::test]
    async fn stub_fetch_details_returns_error_for_unknown_id() {
        let provider = stub();
        let err = provider
            .fetch_details("stub-nonexistent-id")
            .await
            .expect_err("fetch_details should fail for unknown ID");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "stub-nonexistent-id"),
            "expected NotFound, got {err:?}"
        );
    }

    // -- trait-object tests -------------------------------------------------

    #[tokio::test]
    async fn metadata_provider_trait_object_search_works() {
        let provider: Box<dyn MetadataProvider> = Box::new(stub());
        let results = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search through trait object should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Example Title");
    }

    #[tokio::test]
    async fn metadata_provider_trait_object_fetch_details_works() {
        let provider: Box<dyn MetadataProvider> = Box::new(stub());
        let meta = provider
            .fetch_details("stub-movie-matrix")
            .await
            .expect("fetch_details through trait object should succeed");

        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(1999));
    }
}
