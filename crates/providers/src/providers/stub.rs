//! Stub / test metadata provider — returns canned in-memory data.
//!
//! This provider is used to prove out the [`MatchProvider`] trait without
//! any network calls. It also serves as a reference implementation for real
//! providers.

use async_trait::async_trait;

use crate::error::ProviderError;
use crate::traits::MatchProvider;
use crate::types::{ProviderMediaType, ProviderMetadata, ProviderSearchHit, ProviderSearchResult};
use mariner_types::LibraryType;

/// A stub metadata provider that returns fixed, in-memory data.
///
/// Known search queries:
/// - `"Inception"` → one movie result
/// - `"The Matrix"` → two results (movie + TV)
///
/// Known `provider_id` values:
/// - `"stub-movie-inception"` → movie metadata for Inception
/// - `"stub-movie-matrix"` → movie metadata for The Matrix
/// - `"stub-tv-matrix"` → TV metadata for The Matrix (animated series)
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
                    provider_id: "stub-movie-inception".into(),
                    title: "Inception".into(),
                    year: Some(2010),
                    media_type: ProviderMediaType::Movie,
                    runtime: Some(148),
                    overview: Some(
                        "A thief who steals corporate secrets through dream-sharing \
                         technology is given the task of planting an idea."
                            .into(),
                    ),
                    poster_url: Some("https://example.com/posters/inception.jpg".into()),
                    release_date: Some("2010-07-16".into()),
                    vote_average: Some(8.8),
                    vote_count: Some(2500000),
                    content_rating: Some("PG-13".into()),
                    provider: "stub".into(),
                    genres: vec![],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                    ..Default::default()
                },
                ProviderMetadata {
                    provider_id: "stub-movie-matrix".into(),
                    title: "The Matrix".into(),
                    year: Some(1999),
                    media_type: ProviderMediaType::Movie,
                    runtime: Some(136),
                    overview: Some(
                        "A computer hacker learns about the true nature of his \
                         reality and his role in the war against its controllers."
                            .into(),
                    ),
                    poster_url: Some("https://example.com/posters/matrix.jpg".into()),
                    release_date: Some("1999-03-31".into()),
                    vote_average: Some(8.7),
                    vote_count: Some(2000000),
                    content_rating: Some("R".into()),
                    provider: "stub".into(),
                    genres: vec![],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                    ..Default::default()
                },
                ProviderMetadata {
                    provider_id: "stub-tv-matrix".into(),
                    title: "The Matrix: The Animated Series".into(),
                    year: Some(2003),
                    media_type: ProviderMediaType::Tv,
                    runtime: Some(90),
                    overview: Some(
                        "A collection of animated short stories set in the \
                         universe of The Matrix."
                            .into(),
                    ),
                    poster_url: Some("https://example.com/posters/matrix-anime.jpg".into()),
                    release_date: Some("2003-06-03".into()),
                    vote_average: Some(7.2),
                    vote_count: Some(85000),
                    content_rating: None,
                    provider: "stub".into(),
                    genres: vec![],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                    ..Default::default()
                },
                // Full enrichment record for testing the enrichment pipeline.
                ProviderMetadata {
                    provider_id: "stub-movie-full".into(),
                    title: "Full Test Movie".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                    runtime: Some(120),
                    overview: Some("A test movie with full enrichment data.".into()),
                    poster_url: Some("https://example.com/posters/full.jpg".into()),
                    release_date: Some("2020-01-15".into()),
                    vote_average: Some(9.0),
                    vote_count: Some(1000),
                    content_rating: Some("PG".into()),
                    provider: "stub".into(),
                    genres: vec![
                        crate::ProviderGenre {
                            provider_id: Some("28".into()),
                            name: "Action".into(),
                            remote_ids: vec![],
                        },
                        crate::ProviderGenre {
                            provider_id: Some("12".into()),
                            name: "Adventure".into(),
                            remote_ids: vec![],
                        },
                    ],
                    cast: vec![crate::ProviderCastMember {
                        provider_id: Some("101".into()),
                        name: "Jane Doe".into(),
                        character: Some("Hero".into()),
                        order: Some(0),
                        image_url: None,
                        remote_ids: vec![],
                    }],
                    crew: vec![crate::ProviderCrewMember {
                        provider_id: Some("201".into()),
                        name: "John Director".into(),
                        job: "Director".into(),
                        image_url: None,
                        remote_ids: vec![],
                    }],
                    seasons: vec![],
                    artist_credits: vec![],
                    ..Default::default()
                },
                // Full TV enrichment record.
                ProviderMetadata {
                    provider_id: "stub-tv-full".into(),
                    title: "Full Test Show".into(),
                    year: Some(2021),
                    media_type: ProviderMediaType::Tv,
                    runtime: Some(45),
                    overview: Some("A test TV show with full enrichment data.".into()),
                    poster_url: Some("https://example.com/posters/tv-full.jpg".into()),
                    release_date: Some("2021-05-10".into()),
                    vote_average: Some(8.5),
                    vote_count: Some(5000),
                    content_rating: Some("TV-14".into()),
                    provider: "stub".into(),
                    genres: vec![crate::ProviderGenre {
                        provider_id: Some("18".into()),
                        name: "Drama".into(),
                        remote_ids: vec![],
                    }],
                    companies: vec![crate::ProviderCompany {
                        name: "Test Studios".into(),
                        provider_id: Some("999".into()),
                        slug: Some("test-studios".into()),
                    }],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![
                        crate::ProviderSeason {
                            season_number: 1,
                            episode_count: Some(10),
                            provider_id: Some("stub-season-1".into()),
                            name: Some("Season 1".into()),
                            poster_url: None,
                            overview: None,
                            episodes: vec![
                                crate::ProviderEpisode {
                                    season_number: 1,
                                    episode_number: 1,
                                    name: Some("Pilot".into()),
                                    overview: Some("The story begins.".into()),
                                    air_date: Some("2021-05-10".into()),
                                    still_url: Some("https://example.com/stills/s1e1.jpg".into()),
                                    provider_id: Some("stub-ep-101".into()),
                                    ..Default::default()
                                },
                                crate::ProviderEpisode {
                                    season_number: 1,
                                    episode_number: 2,
                                    name: Some("The Sequel".into()),
                                    provider_id: Some("stub-ep-102".into()),
                                    ..Default::default()
                                },
                                crate::ProviderEpisode {
                                    season_number: 1,
                                    episode_number: 3,
                                    name: Some("Payoff".into()),
                                    provider_id: Some("stub-ep-103".into()),
                                    ..Default::default()
                                },
                            ],
                            trailers: vec![crate::ProviderTrailer {
                                name: Some("Season 1 Trailer".into()),
                                url: Some("https://www.youtube.com/watch?v=season1".into()),
                                kind: Some("Trailer".into()),
                                is_official: Some(true),
                                provider_id: Some("stub-season-trailer-1".into()),
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                        crate::ProviderSeason {
                            season_number: 2,
                            episode_count: Some(8),
                            provider_id: Some("stub-season-2".into()),
                            name: None,
                            poster_url: None,
                            overview: None,
                            episodes: vec![
                                crate::ProviderEpisode {
                                    season_number: 2,
                                    episode_number: 1,
                                    name: Some("Arcade".into()),
                                    provider_id: Some("stub-ep-201".into()),
                                    ..Default::default()
                                },
                                crate::ProviderEpisode {
                                    season_number: 2,
                                    episode_number: 2,
                                    name: Some("Boss Fight".into()),
                                    provider_id: Some("stub-ep-202".into()),
                                    ..Default::default()
                                },
                            ],
                            ..Default::default()
                        },
                    ],
                    artist_credits: vec![],
                    trailers: vec![crate::ProviderTrailer {
                        name: Some("Official Trailer".into()),
                        url: Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".into()),
                        kind: Some("Trailer".into()),
                        is_official: Some(true),
                        provider_id: Some("stub-trailer-1".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
        }
    }

    /// Filter known details by title (case-insensitive), returning a search
    /// result for each match. Every result carries the record's own
    /// `media_type` — it does *not* echo the caller's search-scope hint.
    fn search_by_title(&self, query: &str) -> Vec<ProviderSearchResult> {
        let query_lower = query.to_lowercase();

        self.details
            .iter()
            .filter(|m| {
                let title_lower = m.title.to_lowercase();
                // Match if either string contains the other — title-only
                // queries match stored records (e.g. "inception" ⊂ "Inception"),
                // and year-augmented queries match too (e.g. "Inception" ⊂ "Inception 2010").
                title_lower.contains(&query_lower) || query_lower.contains(&title_lower)
            })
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
            .cloned()
    }

    /// Create a `StubProvider` with a custom data set for testing.
    pub fn with_custom_data(details: Vec<ProviderMetadata>) -> Self {
        Self { details }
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
impl MatchProvider for StubProvider {
    fn name(&self) -> &'static str {
        "stub"
    }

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

    async fn search_with_details(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchHit>, ProviderError> {
        let results = self.search(query, media_type).await?;
        Ok(results
            .into_iter()
            .map(|result| {
                let detail = self.find_by_id(&result.provider_id);
                ProviderSearchHit {
                    overview: detail
                        .as_ref()
                        .and_then(|meta| meta.overview.clone())
                        .filter(|value| !value.trim().is_empty()),
                    poster_url: detail.and_then(|meta| meta.poster_url),
                    alternate_titles: Vec::new(),
                    result,
                }
            })
            .collect())
    }

    async fn fetch_summary(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        // In-memory canned data — the detail lookup is already the summary.
        self.fetch_details(provider_id).await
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
    use crate::ProviderMediaType;

    fn stub() -> StubProvider {
        StubProvider::new()
    }

    // -- search tests -------------------------------------------------------

    #[tokio::test]
    async fn stub_search_returns_canned_results_for_known_query() {
        let provider = stub();
        let results = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect("search should succeed for known query");

        assert_eq!(results.len(), 1, "should find exactly one result");
        let r = &results[0];
        assert_eq!(r.provider_id, "stub-movie-inception");
        assert_eq!(r.title, "Inception");
        assert_eq!(r.year, Some(2010));
        assert_eq!(r.media_type, ProviderMediaType::Movie);
    }

    #[tokio::test]
    async fn stub_search_returns_results_with_own_media_types_not_caller_hint() {
        let provider = stub();

        // Search "Matrix" with Movie as the hint — should still return both
        // a movie result and a TV result, each carrying its own actual type.
        let results = provider
            .search("Matrix", &LibraryType::Movie)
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
            .fetch_details("stub-movie-inception")
            .await
            .expect("fetch_details should succeed for known ID");

        assert_eq!(meta.provider_id, "stub-movie-inception");
        assert_eq!(meta.title, "Inception");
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
        let provider: Box<dyn MatchProvider> = Box::new(stub());
        let results = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect("search through trait object should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Inception");
    }

    #[tokio::test]
    async fn metadata_provider_trait_object_fetch_details_works() {
        let provider: Box<dyn MatchProvider> = Box::new(stub());
        let meta = provider
            .fetch_details("stub-movie-matrix")
            .await
            .expect("fetch_details through trait object should succeed");

        assert_eq!(meta.title, "The Matrix");
        assert_eq!(meta.year, Some(1999));
    }

    // ---- extended data tests ----

    #[tokio::test]
    async fn stub_fetch_details_returns_genres() {
        let provider = stub();
        let meta = provider
            .fetch_details("stub-movie-full")
            .await
            .expect("fetch_details should succeed");
        assert_eq!(meta.genres.len(), 2, "should have two genres");
        assert_eq!(meta.genres[0].name, "Action");
        assert_eq!(meta.genres[1].name, "Adventure");
    }

    #[tokio::test]
    async fn stub_fetch_details_returns_empty_genres_for_basic_record() {
        let provider = stub();
        let meta = provider
            .fetch_details("stub-movie-inception")
            .await
            .expect("fetch_details should succeed");
        assert!(
            meta.genres.is_empty(),
            "basic record should have empty genres"
        );
        assert!(meta.cast.is_empty());
        assert!(meta.crew.is_empty());
        assert!(meta.seasons.is_empty());
    }

    #[tokio::test]
    async fn stub_fetch_details_returns_seasons_for_tv() {
        let provider = stub();
        let meta = provider
            .fetch_details("stub-tv-full")
            .await
            .expect("fetch_details should succeed");
        assert_eq!(meta.seasons.len(), 2, "should have two seasons");
        assert_eq!(meta.seasons[0].season_number, 1);
        assert_eq!(meta.seasons[0].name.as_deref(), Some("Season 1"));
        assert_eq!(meta.seasons[1].season_number, 2);
    }

    #[tokio::test]
    async fn stub_fetch_details_returns_cast_and_crew() {
        let provider = stub();
        let meta = provider
            .fetch_details("stub-movie-full")
            .await
            .expect("fetch_details should succeed");
        assert!(!meta.cast.is_empty(), "should have cast");
        assert_eq!(meta.cast[0].name, "Jane Doe");
        assert_eq!(meta.cast[0].character.as_deref(), Some("Hero"));
        assert!(!meta.crew.is_empty(), "should have crew");
        assert_eq!(meta.crew[0].name, "John Director");
        assert_eq!(meta.crew[0].job, "Director");
    }
}
